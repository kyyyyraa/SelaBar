use crate::backend::rates::get_usd_idr;
use crate::backend::store::StoreManager;
use crate::backend::system::diagnose_system;
use crate::backend::BackendServices;
use crate::events::{ScheduleProposal, UiSender};
use crate::logic::executor;
use crate::logic::router::clean_markdown;
use crate::state::{CalendarEvent, ReminderItem};
use chrono::{Datelike, Duration as ChronoDur, Local, NaiveDate, TimeZone};
use regex::Regex;
use std::sync::{atomic::AtomicBool, Arc, OnceLock};

pub const ASK_CHIPS: &[&str] = &[
    "Apa agenda hari ini?",
    "Ringkas notifikasi",
    "Kenapa laptop lambat?",
    "Kurs dolar hari ini?",
];

#[derive(Debug, Clone, PartialEq)]
pub struct InlineMathResult {
    pub expr: String,
    pub value: f64,
    pub display: String,
    pub raw: String,
}

#[derive(Debug, Clone, Copy)]
enum MathTok {
    Num(f64),
    Plus,
    Minus,
    Mul,
    Div,
    Pow,
    Percent,
    LParen,
    RParen,
}

fn parse_math_number(tok: &str) -> Option<f64> {
    if tok.is_empty() {
        return None;
    }
    let has_dot = tok.contains('.');
    let has_comma = tok.contains(',');
    let normalized = if has_dot && has_comma {
        // e.g. 1.500,25 -> Indonesian thousands dots + decimal comma
        let last_dot = tok.rfind('.')?;
        let last_comma = tok.rfind(',')?;
        if last_comma > last_dot {
            tok.replace('.', "").replace(',', ".")
        } else {
            tok.replace(',', "")
        }
    } else if has_comma {
        let parts: Vec<&str> = tok.split(',').collect();
        if parts.len() == 2 && parts[1].len() == 3 && parts[0].len() <= 3 && parts[0] != "0" {
            // Ambiguous like 1,500 — treat single comma in Indonesian input as decimal unless multiple commas
            tok.replace(',', ".")
        } else if parts.len() > 2 && parts[1..].iter().all(|p| p.len() == 3) {
            tok.replace(',', "")
        } else if parts.len() == 2 {
            tok.replace(',', ".")
        } else {
            return None;
        }
    } else if has_dot {
        let parts: Vec<&str> = tok.split('.').collect();
        // Indonesian thousands grouping: e.g. 1.500 or 200.000 or 1.250.000
        if parts.len() >= 2
            && !parts[0].is_empty()
            && parts[0].len() <= 3
            && parts[0] != "0"
            && parts[1..].iter().all(|p| p.len() == 3)
        {
            tok.replace('.', "")
        } else if parts.len() == 2 {
            tok.to_string()
        } else {
            return None;
        }
    } else {
        tok.to_string()
    };
    normalized.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn tokenize_math(s: &str) -> Option<Vec<MathTok>> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || c == '.' || c == ',' {
            let start = i;
            let mut has_digit = c.is_ascii_digit();
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == ',')
            {
                if chars[i].is_ascii_digit() {
                    has_digit = true;
                }
                i += 1;
            }
            if !has_digit {
                return None;
            }
            let slice: String = chars[start..i].iter().collect();
            let val = parse_math_number(&slice)?;
            out.push(MathTok::Num(val));
            continue;
        }
        let tok = match c {
            '+' => MathTok::Plus,
            '-' | '−' | '–' => MathTok::Minus,
            '*' | 'x' | 'X' | '×' | '·' => MathTok::Mul,
            '/' | '÷' | ':' => MathTok::Div,
            '^' => MathTok::Pow,
            '%' => MathTok::Percent,
            '(' => MathTok::LParen,
            ')' => MathTok::RParen,
            _ => return None,
        };
        out.push(tok);
        i += 1;
    }
    if out.is_empty() {
        return None;
    }
    Some(out)
}

struct MathParser<'a> {
    toks: &'a [MathTok],
    pos: usize,
    op_count: usize,
}

impl<'a> MathParser<'a> {
    fn peek(&self) -> Option<MathTok> {
        self.toks.get(self.pos).copied()
    }

    fn parse_expr(&mut self) -> Option<f64> {
        let mut lhs = self.parse_term()?;
        while let Some(tok) = self.peek() {
            match tok {
                MathTok::Plus | MathTok::Minus => {
                    self.pos += 1;
                    self.op_count += 1;
                    let (rhs, is_pct) = self.parse_term_with_pct()?;
                    let delta = if is_pct { lhs * (rhs / 100.0) } else { rhs };
                    lhs = if matches!(tok, MathTok::Plus) {
                        lhs + delta
                    } else {
                        lhs - delta
                    };
                    if !lhs.is_finite() {
                        return None;
                    }
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_term_with_pct(&mut self) -> Option<(f64, bool)> {
        let saved = self.pos;
        if let Some(MathTok::Num(n)) = self.peek() {
            if matches!(self.toks.get(saved + 1), Some(MathTok::Percent))
                && !matches!(
                    self.toks.get(saved + 2),
                    Some(MathTok::Mul | MathTok::Div | MathTok::Pow | MathTok::LParen)
                )
            {
                self.pos = saved + 2;
                self.op_count += 1;
                return Some((n, true));
            }
        }
        Some((self.parse_term()?, false))
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut lhs = self.parse_power()?;
        while let Some(tok) = self.peek() {
            match tok {
                MathTok::Mul => {
                    self.pos += 1;
                    self.op_count += 1;
                    let rhs = self.parse_power()?;
                    lhs *= rhs;
                }
                MathTok::Div => {
                    self.pos += 1;
                    self.op_count += 1;
                    let rhs = self.parse_power()?;
                    if rhs.abs() < 1e-15 {
                        return None;
                    }
                    lhs /= rhs;
                }
                MathTok::LParen => {
                    // Implicit multiplication e.g. 2(3+4)
                    self.op_count += 1;
                    let rhs = self.parse_power()?;
                    lhs *= rhs;
                }
                _ => break,
            }
            if !lhs.is_finite() {
                return None;
            }
        }
        Some(lhs)
    }

    fn parse_power(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        if matches!(self.peek(), Some(MathTok::Pow)) {
            self.pos += 1;
            self.op_count += 1;
            let exp = self.parse_power()?;
            if exp.abs() > 300.0 {
                return None;
            }
            let res = base.powf(exp);
            if !res.is_finite() {
                return None;
            }
            return Some(res);
        }
        Some(base)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(MathTok::Plus) => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(MathTok::Minus) => {
                self.pos += 1;
                Some(-self.parse_unary()?)
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Option<f64> {
        let mut val = self.parse_primary()?;
        while matches!(self.peek(), Some(MathTok::Percent)) {
            self.pos += 1;
            self.op_count += 1;
            val /= 100.0;
        }
        Some(val)
    }

    fn parse_primary(&mut self) -> Option<f64> {
        match self.peek()? {
            MathTok::Num(n) => {
                self.pos += 1;
                Some(n)
            }
            MathTok::LParen => {
                self.pos += 1;
                let inner = self.parse_expr()?;
                if !matches!(self.peek(), Some(MathTok::RParen)) {
                    return None;
                }
                self.pos += 1;
                Some(inner)
            }
            _ => None,
        }
    }
}

fn format_math_outputs(val: f64) -> (String, String) {
    let clean = if val.abs() < 1e-12 { 0.0 } else { val };
    if (clean - clean.round()).abs() < 1e-9 && clean.abs() < 1e15 {
        let iv = clean.round() as i64;
        return (fmt_rupiah_int(iv), iv.to_string());
    }
    let rounded = (clean * 1_000_000.0).round() / 1_000_000.0;
    let raw = format!("{:.6}", rounded)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string();
    let display = if let Some((int_s, frac_s)) = raw.split_once('.') {
        let neg = int_s.starts_with('-');
        let abs_int: i64 = int_s.trim_start_matches('-').parse().unwrap_or(0);
        let grouped = fmt_rupiah_int(abs_int);
        if neg {
            format!("-{},{}", grouped, frac_s)
        } else {
            format!("{},{}", grouped, frac_s)
        }
    } else {
        raw.clone()
    };
    (display, raw)
}

/// Evaluates iPhone-style inline math expressions ending with `=`, e.g. `21 x 70 =` -> `1.470`.
/// Returns `None` for non-math queries or incomplete/invalid expressions so normal AI prompts pass through.
pub fn eval_inline_math(input: &str) -> Option<InlineMathResult> {
    let trimmed = input.trim();
    if trimmed.contains('\n') || !trimmed.ends_with('=') {
        return None;
    }
    let expr = trimmed.strip_suffix('=')?.trim();
    if expr.is_empty() || expr.contains('=') {
        return None;
    }
    let toks = tokenize_math(expr)?;
    let mut parser = MathParser {
        toks: &toks,
        pos: 0,
        op_count: 0,
    };
    let val = parser.parse_expr()?;
    if parser.pos != toks.len() || !val.is_finite() || parser.op_count == 0 {
        return None;
    }
    let (display, raw) = format_math_outputs(val);
    Some(InlineMathResult {
        expr: expr.to_string(),
        value: val,
        display,
        raw,
    })
}

/// Instant macOS Spotlight-style app match for Mode Ask (launches apps locally without invoking AI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotlightAppMatch {
    pub key: String,
    pub label: String,
    pub app_id: Option<String>,
}

pub fn match_spotlight_app(input: &str) -> Option<SpotlightAppMatch> {
    let apps = crate::backend::system::cached_installed_apps_nonblocking();
    match_spotlight_app_with_cache(input, &apps)
}

fn match_spotlight_app_with_cache(
    input: &str,
    installed: &[crate::events::InstalledApp],
) -> Option<SpotlightAppMatch> {
    let trimmed = input.trim();
    if trimmed.len() < 2
        || trimmed.contains('\n')
        || trimmed.ends_with('=')
        || trimmed.ends_with('?')
    {
        return None;
    }

    let low = trimmed.to_lowercase();
    let cleaned = low
        .strip_prefix("buka ")
        .or_else(|| low.strip_prefix("open "))
        .or_else(|| low.strip_prefix("launch "))
        .unwrap_or(&low)
        .trim();
    if cleaned.len() < 2 {
        return None;
    }
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.is_empty() || words.len() > 3 {
        return None;
    }

    // Never hijack natural-language AI questions, prompts, or commands
    const NON_APP_WORDS: &[&str] = &[
        "apa", "siapa", "kenapa", "mengapa", "bagaimana", "gimana", "berapa", "kapan", "dimana",
        "cara", "tolong", "buat", "buatkan", "tulis", "jelaskan", "cari", "ringkas", "terjemahkan",
        "translate", "what", "why", "how", "who", "when", "where", "explain", "write", "make",
        "fix", "help", "ke", "di", "yang", "itu", "ini", "untuk", "dengan", "dari",
    ];
    if words.iter().any(|w| NON_APP_WORDS.contains(w)) {
        return None;
    }

    const EXTRA_APPS: &[(&str, &str, &[&str])] = &[
        ("terminal", "Terminal", &["terminal", "wt", "windows terminal"]),
        ("cmd", "Command Prompt", &["cmd", "command prompt"]),
        ("powershell", "PowerShell", &["powershell", "pwsh"]),
        ("chatgpt", "ChatGPT", &["chatgpt"]),
        ("claude", "Claude", &["claude"]),
    ];
    for &(key, label, aliases) in EXTRA_APPS {
        if aliases.iter().any(|&a| cleaned == a) {
            return Some(SpotlightAppMatch {
                key: key.to_string(),
                label: label.to_string(),
                app_id: None,
            });
        }
    }

    // 1. Exact alias match against curated APPS table (e.g. "chrome", "vscode", "spotify", "wa", "calc")
    for def in crate::logic::intent::APPS {
        if cleaned == def.key || def.aliases.iter().any(|&a| cleaned == a) {
            return Some(SpotlightAppMatch {
                key: def.key.to_string(),
                label: def.label.to_string(),
                app_id: None,
            });
        }
    }

    // 2. Match against cached Windows installed apps (AppsFolder + Start Menu shortcuts)
    if cleaned.len() >= 3 {
        let mut best: Option<(i32, usize, &crate::events::InstalledApp)> = None;
        for app in installed {
            let name_low = app.name.trim().to_lowercase();
            if name_low.is_empty()
                || name_low.contains("uninstall")
                || name_low.contains("readme")
                || name_low.contains("help")
                || name_low.contains("manual")
            {
                continue;
            }
            let tier = if name_low == cleaned {
                4
            } else if name_low
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| w == cleaned)
            {
                3
            } else if name_low.starts_with(cleaned) {
                2
            } else {
                0
            };
            if tier > 0 {
                let name_len = name_low.len();
                let replace = match best {
                    None => true,
                    Some((bt, bl, _)) => tier > bt || (tier == bt && name_len < bl),
                };
                if replace {
                    best = Some((tier, name_len, app));
                }
            }
        }
        if let Some((_, _, app)) = best {
            return Some(SpotlightAppMatch {
                key: app.name.clone(),
                label: app.name.clone(),
                app_id: Some(app.id.clone()),
            });
        }
    }

    // 3. Curated prefix autocomplete for >= 4 chars (e.g. "chro" -> Chrome, "spot" -> Spotify, "disc" -> Discord)
    if cleaned.len() >= 4 && words.len() == 1 {
        for def in crate::logic::intent::APPS {
            if def.key.starts_with(cleaned)
                || def.label.to_lowercase().starts_with(cleaned)
                || def
                    .aliases
                    .iter()
                    .any(|a| a.len() >= 4 && a.starts_with(cleaned))
            {
                return Some(SpotlightAppMatch {
                    key: def.key.to_string(),
                    label: def.label.to_string(),
                    app_id: None,
                });
            }
        }
    }

    None
}

pub fn strip_tool_markup(t: &str) -> String {
    let mut x = t.to_string();
    for (open, close) in [
        ("<minimax>", "</minimax>"),
        ("<invoke", "</invoke>"),
        ("<parameter", "</parameter>"),
    ] {
        for _ in 0..20 {
            let low = x.to_ascii_lowercase();
            let Some(a) = low.find(open) else { break };
            if let Some(rel_b) = low[a..].find(close) {
                let b = a + rel_b + close.len();
                x = format!("{}{}", &x[..a], &x[b..]);
            } else {
                x.truncate(a);
                break;
            }
        }
    }
    x.replace("</invoke>", "")
        .replace("</parameter>", "")
        .replace("</minimax>", "")
        .replace("[object Object]", "")
}

pub fn clean_answer(t: &str) -> String {
    let s = strip_tool_markup(t);
    clean_markdown(&s)
}

pub fn format_tanggal_id(d: NaiveDate) -> String {
    let weekday = match d.weekday() {
        chrono::Weekday::Mon => "Senin",
        chrono::Weekday::Tue => "Selasa",
        chrono::Weekday::Wed => "Rabu",
        chrono::Weekday::Thu => "Kamis",
        chrono::Weekday::Fri => "Jumat",
        chrono::Weekday::Sat => "Sabtu",
        chrono::Weekday::Sun => "Minggu",
    };
    let month = month_name_id(d.month());
    format!("{}, {} {} {}", weekday, d.day(), month, d.year())
}

pub fn month_name_id(m: u32) -> &'static str {
    match m {
        1 => "Januari",
        2 => "Februari",
        3 => "Maret",
        4 => "April",
        5 => "Mei",
        6 => "Juni",
        7 => "Juli",
        8 => "Agustus",
        9 => "September",
        10 => "Oktober",
        11 => "November",
        12 => "Desember",
        _ => "",
    }
}

/// First date from today on with this day, in the given month or the next month that has it.
fn next_date(today: NaiveDate, day: u32, month: Option<u32>) -> Option<NaiveDate> {
    (0..=48u32)
        .filter_map(|n| {
            let m0 = today.month0() + n;
            let (y, m) = (today.year() + (m0 / 12) as i32, m0 % 12 + 1);
            (month.is_none_or(|want| want == m)).then(|| NaiveDate::from_ymd_opt(y, m, day)).flatten()
        })
        .find(|d| *d >= today)
}

pub fn parse_schedule(q: &str) -> Option<ScheduleProposal> {
    let s = q.to_lowercase();
    let is_sched = [
        "jadwal",
        "buat jadwal",
        "meeting",
        "rapat",
        "agenda",
        "janji",
        "konsultasi",
        "presentasi",
    ]
    .iter()
    .any(|kw| s.contains(kw));
    if !is_sched {
        return None;
    }

    static TIME1_RE: OnceLock<Regex> = OnceLock::new();
    static TIME2_RE: OnceLock<Regex> = OnceLock::new();
    let re1 = TIME1_RE.get_or_init(|| Regex::new(r"(?:jam|pukul)\s*(\d{1,2})(?:[:.](\d{2}))?").unwrap());
    let re2 = TIME2_RE.get_or_init(|| Regex::new(r"\b(\d{1,2}):(\d{2})\b").unwrap());

    let (hh, mm): (u32, String) = if let Some(cap) = re1.captures(&s) {
        let h = cap[1].parse::<u32>().ok()?;
        let m = cap.get(2).map(|x| x.as_str().to_string()).unwrap_or_else(|| "00".to_string());
        (h, m)
    } else if let Some(cap) = re2.captures(&s) {
        (cap[1].parse::<u32>().ok()?, cap[2].to_string())
    } else {
        return None;
    };
    if hh > 23 {
        return None;
    }

    let today = Local::now().date_naive();
    let mut target_d = today;

    static DATE_NUM_RE: OnceLock<Regex> = OnceLock::new();
    static DATE_MON_RE: OnceLock<Regex> = OnceLock::new();
    let dn = DATE_NUM_RE.get_or_init(|| Regex::new(r"(?:tanggal|tgl)\s*(\d{1,2})(?:\s*[/-]\s*(\d{1,2}))?\b").unwrap());
    let dm = DATE_MON_RE.get_or_init(|| {
        Regex::new(r"\b(\d{1,2})\s+(januari|februari|maret|april|mei|juni|juli|agustus|september|oktober|november|desember)\b")
            .unwrap()
    });

    // "tanggal 5 maret" also matches the plain day pattern, so the month name goes first.
    if let Some(cap) = dm.captures(&s) {
        const MONTHS: [&str; 12] = [
            "januari", "februari", "maret", "april", "mei", "juni", "juli", "agustus", "september",
            "oktober", "november", "desember",
        ];
        let day = cap[1].parse::<u32>().ok()?;
        let mon = MONTHS.iter().position(|m| *m == &cap[2])? as u32 + 1;
        target_d = next_date(today, day, Some(mon))?;
    } else if let Some(cap) = dn.captures(&s) {
        let day = cap[1].parse::<u32>().ok()?;
        let mon = cap.get(2).and_then(|x| x.as_str().parse::<u32>().ok());
        target_d = next_date(today, day, mon)?;
    } else if s.contains("lusa") {
        target_d = today + ChronoDur::days(2);
    } else if s.contains("besok") {
        target_d = today + ChronoDur::days(1);
    }

    static STRIP_VERBS_RE: OnceLock<Regex> = OnceLock::new();
    static STRIP_TIME_RE: OnceLock<Regex> = OnceLock::new();
    static STRIP_WORDS_RE: OnceLock<Regex> = OnceLock::new();
    static STRIP_LINK_PHRASE_RE: OnceLock<Regex> = OnceLock::new();
    let sv = STRIP_VERBS_RE.get_or_init(|| Regex::new(r"(?i)\b(?:buat|bikin|buatkan|jadwalkan|schedule|tambah)\b").unwrap());
    let st = STRIP_TIME_RE.get_or_init(|| Regex::new(r"(?i)(?:jam|pukul)\s*\d{1,2}(?:[:.]\d{0,2})?|\b\d{1,2}:\d{2}\b|(?:tanggal|tgl)\s*\d{1,2}(?:\s*\d{1,2})?").unwrap());
    let sw = STRIP_WORDS_RE.get_or_init(|| Regex::new(r"(?i)\b(?:besok|lusa|hari ini|nanti|malam ini|sore|pagi|siang|januari|februari|maret|april|mei|juni|juli|agustus|september|oktober|november|desember)\b").unwrap());
    let sl = STRIP_LINK_PHRASE_RE.get_or_init(|| Regex::new(r"(?i)\b(?:berikut\s+linknya|dengan\s+link(?:nya)?|linknya|ini\s+linknya|link)\b").unwrap());

    let extracted_link = crate::backend::system::detect_meeting_link(q)
        .map(|l| l.url)
        .unwrap_or_default();
    let mut title = if !extracted_link.is_empty() {
        q.replace(&extracted_link, " ")
    } else {
        q.to_string()
    };
    title = sl.replace_all(&title, " ").to_string();
    title = st.replace_all(&title, " ").to_string();
    title = dm.replace_all(&title, " ").to_string();
    title = sw.replace_all(&title, " ").to_string();
    title = sv.replace_all(&title, " ").to_string();
    let cleaned_title: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let final_title = if cleaned_title.is_empty() {
        "Agenda".to_string()
    } else {
        cleaned_title.chars().take(60).collect()
    };

    Some(ScheduleProposal {
        title: final_title,
        at_iso: format!("{}T{:02}:{}", target_d.format("%Y-%m-%d"), hh, mm),
        note: extracted_link,
    })
}

pub async fn slow_answer() -> String {
    let d = diagnose_system().await;
    if d.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let r = d.get("reason").and_then(|v| v.as_str()).unwrap_or("tidak diketahui");
        return format!("Gagal membaca kondisi laptop: {}.", r);
    }
    let cpu = d.get("cpu_pct").and_then(|v| v.as_f64()).map(|n| format!("{}%", n.round() as i64)).unwrap_or_else(|| "tidak terbaca".into());
    let ram = match (d.get("ram_used_gb").and_then(|v| v.as_f64()), d.get("ram_total_gb").and_then(|v| v.as_f64())) {
        (Some(u), Some(t)) => format!("{} / {} GB", u, t),
        _ => "tidak terbaca".into(),
    };
    let disk = d.get("disk_c_free_gb").and_then(|v| v.as_f64()).map(|n| format!("{} GB bebas", n)).unwrap_or_else(|| "tidak terbaca".into());

    let mut lines = vec![
        "Kondisi laptop sekarang:".to_string(),
        format!("- CPU: {}", cpu),
        format!("- RAM: {}", ram),
        format!("- Disk C: {}", disk),
    ];
    if let Some(procs) = d.get("top_processes").and_then(|v| v.as_array()) {
        let top: Vec<String> = procs
            .iter()
            .take(5)
            .filter_map(|p| {
                let name = p.get("name").and_then(|v| v.as_str())?;
                let mb = p.get("mem_mb").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i64;
                Some(format!("{} ({} MB)", name, mb))
            })
            .collect();
        if !top.is_empty() {
            lines.push(format!("- Proses teratas: {}", top.join(", ")));
        }
    }
    if let Some(notes) = d.get("notes").and_then(|v| v.as_array()) {
        let ns: Vec<&str> = notes.iter().filter_map(|v| v.as_str()).collect();
        if !ns.is_empty() {
            lines.push(String::new());
            lines.push(format!("Catatan: {}", ns.join("; ")));
        }
    }
    lines.join("\n")
}

fn fmt_rupiah_int(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    if n < 0 {
        out.push('-');
    }
    out.chars().rev().collect()
}

pub(crate) async fn rate_answer() -> String {
    let r = get_usd_idr().await;
    if r.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let reason = r.get("reason").and_then(|v| v.as_str()).unwrap_or("tidak diketahui");
        return format!("Gagal mengambil kurs: {}.", reason);
    }
    let rate = r.get("rate").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i64;
    let source = r.get("source").and_then(|v| v.as_str()).unwrap_or("-");
    let when = r
        .get("fetched_at_ms")
        .and_then(|v| v.as_i64())
        .and_then(|ms| Local.timestamp_millis_opt(ms).single())
        .map(|dt| dt.format("%d/%m/%Y %H:%M").to_string())
        .unwrap_or_else(|| "tidak diketahui".to_string());
    format!(
        "Kurs USD/IDR: {} rupiah per 1 dolar.\nSumber: {} (diambil {}).",
        fmt_rupiah_int(rate),
        source,
        when
    )
}

pub async fn run_ask_query(svc: BackendServices, run_id: u64, q: String) {
    executor::run_ask_harness(&svc, run_id, &q).await;
}

pub async fn run_ask_query_cancellable(
    svc: BackendServices,
    run_id: u64,
    q: String,
    cancel: Option<Arc<AtomicBool>>,
) {
    executor::run_ask_harness_cancellable(&svc, run_id, &q, cancel).await;
}

pub async fn run_ask_query_with_attachments(
    svc: BackendServices,
    run_id: u64,
    q: String,
    attachments: Vec<crate::backend::clipboard::PastedAttachment>,
    cancel: Option<Arc<AtomicBool>>,
) {
    executor::run_ask_harness_with_attachments(&svc, run_id, &q, &attachments, cancel).await;
}

/// Makes sure the note holds the full URL for the Join banner without losing what else it says.
fn keep_link_in_note(note: &str, url: &str) -> String {
    if note.contains(url) {
        return note.to_string();
    }
    let bare = url.trim_start_matches("https://").trim_start_matches("http://");
    if note.contains(bare) {
        note.replacen(bare, url, 1)
    } else {
        format!("{} {url}", note.trim())
    }
}

pub fn accept_proposal_to_calendar(
    store: &StoreManager,
    ui: &UiSender,
    p: &ScheduleProposal,
) -> CalendarEvent {
    let mut cal: Vec<CalendarEvent> = serde_json::from_value(store.get("calendarEvents")).unwrap_or_default();
    let (date, time) = p.at_iso.split_once('T').unwrap_or((&p.at_iso, "09:00"));
    let ms = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .ok()
        .and_then(|d| {
            let hm: Vec<&str> = time.split(':').collect();
            let hh = hm.first()?.parse::<u32>().ok()?;
            let mm = hm.get(1)?.parse::<u32>().ok()?;
            let naive = d.and_hms_opt(hh, mm, 0)?;
            Local.from_local_datetime(&naive).single().map(|dt| dt.timestamp_millis())
        })
        .unwrap_or_else(crate::state::now_unix_ms);

    // The model sometimes truncates the meeting URL out of the title.
    // Keep it in the note so the Join banner can still find it later.
    let mut note = p.note.clone();
    if note.trim().is_empty() {
        if let Some(link) = crate::backend::system::detect_meeting_link(&p.title) {
            note = link.url;
        }
    } else if let Some(link) = crate::backend::system::detect_meeting_link(&note) {
        note = keep_link_in_note(&note, &link.url);
    }
    // Follow-up "masukin linknya <url>" after creating the same event must
    // UPDATE that event, not create a duplicate. Match by title + start time
    // (within 2 minutes), preferring the most recent one.
    let title_low = p.title.trim().to_lowercase();
    let existing = cal
        .iter()
        .enumerate()
        .filter(|(_, ev)| ev.title.trim().to_lowercase() == title_low && (ev.at - ms).abs() <= 120_000)
        .max_by_key(|(_, ev)| ev.at)
        .map(|(i, _)| i);
    let (id, saved_event) = if let Some(idx) = existing {
        let ev = &mut cal[idx];
        if !note.trim().is_empty() {
            ev.note = note.clone();
        }
        (ev.id.clone(), ev.clone())
    } else {
        let id = format!("cal{}", crate::state::now_unix_ms());
        let ev = CalendarEvent {
            id: id.clone(),
            title: p.title.clone(),
            at: ms,
            date: date.to_string(),
            time: time.to_string(),
            end_time: String::new(),
            end_at: 0,
            note,
            ..Default::default()
        };
        cal.push(ev.clone());
        (id, ev)
    };
    if cal.len() > 200 {
        let drop = cal.len() - 200;
        cal.drain(..drop);
    }
    if let Ok(v) = serde_json::to_value(&cal) {
        store.set(Some(ui), "calendarEvents", v);
    }

    let mut rems: Vec<ReminderItem> = serde_json::from_value(store.get("reminders")).unwrap_or_default();
    if let Some(r) = rems.iter_mut().find(|r| r.id == id) {
        r.at = ms;
        r.message = p.title.clone();
    } else {
        rems.push(ReminderItem {
            id,
            at: ms,
            message: p.title.clone(),
        });
    }
    if let Ok(v) = serde_json::to_value(&rems) {
        store.set(Some(ui), "reminders", v);
    }
    saved_event
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_followup_updates_same_event_no_duplicate() {
        // Simulate the store-level upsert: same title + same start time must
        // update the existing event note, not push a second event.
        let mut cal: Vec<CalendarEvent> = vec![CalendarEvent {
            id: "cal1".into(),
            title: "Kelas Sosio".into(),
            at: 1_000_000,
            date: "2026-11-19".into(),
            time: "12:00".into(),
            end_time: String::new(),
            end_at: 0,
            note: String::new(),
            ..Default::default()
        }];
        let p = ScheduleProposal {
            title: "Kelas Sosio".into(),
            at_iso: "1970-01-01T00:16".into(), // not used directly here
            note: "https://meet.google.com/hya-ermm-afg".into(),
        };
        let ms = 1_000_000i64;
        let title_low = p.title.trim().to_lowercase();
        let existing = cal.iter().enumerate()
            .filter(|(_, ev)| ev.title.trim().to_lowercase() == title_low && (ev.at - ms).abs() <= 120_000)
            .max_by_key(|(_, ev)| ev.at)
            .map(|(i, _)| i);
        assert_eq!(existing, Some(0));
        if let Some(idx) = existing { cal[idx].note = p.note.clone(); }
        assert_eq!(cal.len(), 1);
        assert_eq!(cal[0].note, "https://meet.google.com/hya-ermm-afg");
        assert!(crate::backend::system::detect_meeting_link(&cal[0].note).is_some());
    }

    #[test]
    fn truncated_meet_title_keeps_link_in_note() {
        // The model truncated the URL mid-code; detection correctly refuses
        // the partial link, but a FULL link in the title must be recovered
        // into the note when the note is empty.
        let partial = "rapat berikut linknya https://meet.google.com/hya-erm";
        assert!(crate::backend::system::detect_meeting_link(partial).is_none());

        let full = "rapat himpunan https://meet.google.com/hya-ermd-afg";
        let note = String::new();
        let recovered = if note.trim().is_empty() {
            crate::backend::system::detect_meeting_link(full).map(|l| l.url)
        } else {
            None
        };
        assert_eq!(recovered.as_deref(), Some("https://meet.google.com/hya-ermd-afg"));
    }

    #[test]
    fn reminder_message_with_zoom_link_detected() {
        let msg = "Weekly Sync https://us05web.zoom.us/j/98765432100?pwd=Ab12";
        let link = crate::backend::system::detect_meeting_link(msg);
        assert!(link.is_some());
    }

    #[test]
    fn parses_round_and_exact_hours() {
        let p1 = parse_schedule("buat jadwal rapat besok jam 7").unwrap();
        assert!(p1.at_iso.ends_with("T07:00"));
        assert!(p1.title.to_lowercase().contains("rapat"));

        let p2 = parse_schedule("meeting klien jam 19.30").unwrap();
        assert!(p2.at_iso.ends_with("T19:30"));

        let p3 = parse_schedule(
            "jadwalkan rapat himpunan hari ini jam 19:45 berikut linknya https://meet.google.com/hya-ermn-afg",
        )
        .unwrap();
        assert_eq!(p3.title, "rapat himpunan");
        assert_eq!(p3.note, "https://meet.google.com/hya-ermn-afg");
        assert!(p3.at_iso.ends_with("T19:45"));
    }

    #[test]
    fn schedule_dates_land_in_the_month_that_was_said() {
        use super::next_date;
        use chrono::NaiveDate;
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let today = d(2026, 12, 29);
        assert_eq!(next_date(today, 5, Some(3)), Some(d(2027, 3, 5)));
        assert_eq!(next_date(today, 28, None), Some(d(2027, 1, 28)));
        assert_eq!(next_date(today, 30, None), Some(d(2026, 12, 30)));
        assert_eq!(next_date(d(2027, 4, 30), 31, None), Some(d(2027, 5, 31)));
        assert_eq!(next_date(today, 29, Some(2)), Some(d(2028, 2, 29)));
        assert_eq!(next_date(today, 32, None), None);
        let iso = |q: &str| parse_schedule(q).unwrap().at_iso;
        assert!(iso("rapat tanggal 5 maret jam 10").contains("-03-05T10:00"));
        assert!(iso("rapat tgl 7/8 jam 9").contains("-08-07T09:00"));
        assert!(iso("rapat tanggal 12 10:30").contains("-12T10:30"));
    }

    #[test]
    fn a_note_keeps_its_text_next_to_the_link() {
        use super::keep_link_in_note;
        assert_eq!(
            keep_link_in_note("Bawa laptop. https://meet.google.com/hya-ermn-afg", "https://meet.google.com/hya-ermn-afg"),
            "Bawa laptop. https://meet.google.com/hya-ermn-afg"
        );
        assert_eq!(keep_link_in_note("meet.google.com/x", "https://meet.google.com/x"), "https://meet.google.com/x");
    }

    #[test]
    fn strip_tool_markup_is_safe_on_multibyte_unicode() {
        let s = "İstanbul <invoke name=\"weather\"><parameter name=\"location\">İzmir</parameter></invoke> cerah.";
        let out = strip_tool_markup(s);
        assert_eq!(out, "İstanbul  cerah.");
    }

    #[test]
    fn inline_math_evaluates_iphone_style_equals_expressions() {
        let m1 = eval_inline_math("21 x 70 =").unwrap();
        assert_eq!(m1.raw, "1470");
        assert_eq!(m1.display, "1.470");

        let m2 = eval_inline_math("(15 + 5) / 4 =").unwrap();
        assert_eq!(m2.raw, "5");
        assert_eq!(m2.display, "5");

        let m3 = eval_inline_math("200.000 - 20% =").unwrap();
        assert_eq!(m3.raw, "160000");
        assert_eq!(m3.display, "160.000");

        let m4 = eval_inline_math("10 / 4 =").unwrap();
        assert_eq!(m4.raw, "2.5");
        assert_eq!(m4.display, "2,5");

        let m5 = eval_inline_math("50% * 80 =").unwrap();
        assert_eq!(m5.raw, "40");

        let m6 = eval_inline_math("2^10 =").unwrap();
        assert_eq!(m6.raw, "1024");
        assert_eq!(m6.display, "1.024");

        let m7 = eval_inline_math("2(3 + 4) =").unwrap();
        assert_eq!(m7.raw, "14");

        // Must NOT trigger without trailing '=', on division by zero, bare single number, or natural text
        assert!(eval_inline_math("21 x 70").is_none());
        assert!(eval_inline_math("10 / 0 =").is_none());
        assert!(eval_inline_math("42 =").is_none());
        assert!(eval_inline_math("apa itu 2 + 2 =").is_none());
    }

    #[test]
    fn spotlight_matches_bare_apps_without_hijacking_ai_questions() {
        let installed = vec![
            crate::events::InstalledApp {
                id: "Antigravity.App".into(),
                name: "Antigravity".into(),
                aumid: "Antigravity.App".into(),
                path: String::new(),
                use_count: 0,
            },
            crate::events::InstalledApp {
                id: "CapCut.App".into(),
                name: "CapCut".into(),
                aumid: "CapCut.App".into(),
                path: String::new(),
                use_count: 0,
            },
        ];

        assert_eq!(
            match_spotlight_app_with_cache("chrome", &installed).map(|m| m.label),
            Some("Chrome".to_string())
        );
        assert_eq!(
            match_spotlight_app_with_cache("buka spotify", &installed).map(|m| m.label),
            Some("Spotify".to_string())
        );
        assert_eq!(
            match_spotlight_app_with_cache("vscode", &installed).map(|m| m.label),
            Some("VS Code".to_string())
        );
        assert_eq!(
            match_spotlight_app_with_cache("antigravity", &installed).map(|m| m.label),
            Some("Antigravity".to_string())
        );
        assert_eq!(
            match_spotlight_app_with_cache("cap", &installed).map(|m| m.label),
            Some("CapCut".to_string())
        );

        // Must NOT hijack questions, sentences, or math
        assert!(match_spotlight_app_with_cache("chrome kenapa lemot", &installed).is_none());
        assert!(match_spotlight_app_with_cache("cara hapus cache chrome", &installed).is_none());
        assert!(match_spotlight_app_with_cache("apa itu vscode", &installed).is_none());
        assert!(match_spotlight_app_with_cache("21 x 70 =", &installed).is_none());
        assert!(match_spotlight_app_with_cache("gimana cara pakai figma", &installed).is_none());
    }
}

use crate::events::{LrcLine, LrcResult};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const ENDPOINT: &str = "https://lrclib.net";
const UA: &str = concat!("SelaBar/", env!("CARGO_PKG_VERSION"), " (lyrics)");
const CACHE_CAP: usize = 25;

#[derive(Clone)]
struct CacheState {
    map: HashMap<String, LrcResult>,
    order: Vec<String>,
}

fn cache() -> &'static Mutex<CacheState> {
    static CELL: OnceLock<Mutex<CacheState>> = OnceLock::new();
    CELL.get_or_init(|| {
        Mutex::new(CacheState {
            map: HashMap::new(),
            order: Vec::new(),
        })
    })
}

fn cache_get(key: &str) -> Option<LrcResult> {
    cache().lock().ok()?.map.get(key).cloned()
}

fn cache_put(key: String, val: LrcResult) {
    if let Ok(mut st) = cache().lock() {
        if st.map.contains_key(&key) {
            st.map.insert(key, val);
            return;
        }
        st.map.insert(key.clone(), val);
        st.order.push(key);
        if st.order.len() > CACHE_CAP {
            let old = st.order.remove(0);
            st.map.remove(&old);
        }
    }
}

/// Strip YouTube junk from a raw media title safely (sorts/merges bracket ranges & respects UTF-8 boundaries).
pub fn clean_title(raw: &str) -> String {
    let mut t = raw.trim().to_string();
    let junk_words = [
        "official",
        "video",
        "lyric",
        "audio",
        "mv",
        "hd",
        "4k",
        "visualizer",
        "color coded",
        "sub",
        "temps",
        "m/v",
        "music video",
        "performance",
    ];

    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (open, close) in [('{', '}'), ('[', ']'), ('(', ')')] {
        let mut search_from = 0usize;
        while search_from < t.len() {
            let Some(rel_open) = t[search_from..].find(open) else {
                break;
            };
            let start = search_from + rel_open;
            let after_open = start + open.len_utf8();
            if let Some(rel_close) = t[after_open..].find(close) {
                let end_inner = after_open + rel_close;
                let end_outer = end_inner + close.len_utf8();
                let inner = t[after_open..end_inner].to_lowercase();
                if junk_words.iter().any(|w| inner.contains(w)) {
                    ranges.push((start, end_outer));
                }
                search_from = end_outer;
            } else {
                break;
            }
        }
    }

    if !ranges.is_empty() {
        ranges.sort_by_key(|r| (r.0, r.1));
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
        for (a, b) in ranges {
            if let Some(last) = merged.last_mut() {
                if a <= last.1 {
                    last.1 = last.1.max(b);
                    continue;
                }
            }
            merged.push((a, b));
        }

        let mut out = String::new();
        let mut last = 0;
        for (a, b) in merged {
            if a >= last && b <= t.len() && t.is_char_boundary(a) && t.is_char_boundary(b) {
                out.push_str(&t[last..a]);
                last = b;
            }
        }
        out.push_str(&t[last..]);
        t = out;
    }

    if let Some(p) = t.find('|') {
        t.truncate(p);
    }

    loop {
        let trimmed = t.trim().to_lowercase();
        let changed = ["hd", "4k", "official", "video", "lyric", "lyrics", "audio"]
            .iter()
            .any(|w| {
                trimmed
                    .rsplit_once(' ')
                    .map(|(_, last)| last == *w)
                    .unwrap_or(false)
            });
        if changed {
            t = t
                .trim()
                .rsplit_once(' ')
                .map(|(a, _)| a.to_string())
                .unwrap_or(t);
        } else {
            break;
        }
    }

    let t = t.replace(['"', '\u{201c}', '\u{201d}'], "");
    t.split_whitespace().collect::<Vec<_>>().join(" ").trim().to_string()
}

pub fn split_artist(raw: &str) -> (String, String) {
    let t = raw.trim();
    for sep in [" - ", " – ", " — "] {
        if let Some(p) = t.find(sep) {
            let a = t[..p].trim().to_string();
            let b = t[p + sep.len()..].trim().to_string();
            if !a.is_empty() && !b.is_empty() {
                return (a, b);
            }
        }
    }
    (String::new(), t.to_string())
}

/// Strip YouTube Music auto-generated channel / label suffixes (e.g. "Alkateri - Topic" -> "Alkateri").
pub fn clean_artist(raw: &str) -> String {
    let mut a = raw.trim().to_string();
    loop {
        let low = a.to_lowercase();
        let mut stripped: Option<&str> = None;
        for suf in [
            " - topic",
            " – topic",
            " — topic",
            " (topic)",
            " [topic]",
            " official music channel",
            " official channel",
            " official music",
            " official",
            " vevo",
        ] {
            if low.ends_with(suf) && a.len() > suf.len() {
                let cut = a.len() - suf.len();
                if a.is_char_boundary(cut) {
                    stripped = Some(a[..cut].trim());
                    break;
                }
            }
        }
        // Handle fused YouTube VEVO channels like "NadinAmizahVEVO" or "TulusVEVO"
        if stripped.is_none() && low.ends_with("vevo") && a.len() > 6 {
            let cut = a.len() - 4;
            if a.is_char_boundary(cut) {
                stripped = Some(a[..cut].trim());
            }
        }
        match stripped {
            Some(next) if !next.is_empty() => a = next.to_string(),
            _ => break,
        }
    }
    a.split_whitespace().collect::<Vec<_>>().join(" ").trim().to_string()
}

pub fn parse_lrc(lrc: &str) -> Vec<(u64, String)> {
    let mut offset_ms: i64 = 0;
    for cap in lrc.split('\n') {
        let low = cap.trim().to_lowercase();
        if low.starts_with("[offset:") && low.ends_with(']') {
            offset_ms = low[8..low.len() - 1].trim().parse::<i64>().unwrap_or(0);
            break;
        }
    }

    let mut out: Vec<(u64, String)> = Vec::new();
    for line in lrc.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let mut stamps: Vec<u64> = Vec::new();
        let mut rest = line;
        loop {
            let trimmed = rest.trim_start();
            if !trimmed.starts_with('[') {
                break;
            }
            let Some(close) = trimmed.find(']') else {
                break;
            };
            let tag = &trimmed[1..close];
            let after = &trimmed[close + 1..];
            // UTF-8 safe check: metadata tags start with >=2 ASCII alphabetic chars (ar, ti, al, ...)
            let mut chars = tag.chars();
            let c0 = chars.next();
            let c1 = chars.next();
            let is_meta = matches!((c0, c1), (Some(a), Some(b)) if a.is_ascii_alphabetic() && b.is_ascii_alphabetic());
            if is_meta {
                rest = after;
                continue;
            }

            let mut parts = tag.split([':', '.']);
            let mm = parts.next().unwrap_or("");
            let ss = parts.next().unwrap_or("");
            let frac = parts.next().unwrap_or("");
            if mm.trim().parse::<u64>().is_err() || ss.trim().parse::<u64>().is_err() {
                break;
            }
            let frac_trimmed = frac.trim();
            let frac_ms = match frac_trimmed.len() {
                0 => 0,
                1 => frac_trimmed.parse::<u64>().unwrap_or(0) * 100,
                2 => frac_trimmed.parse::<u64>().unwrap_or(0) * 10,
                _ => {
                    let f: String = frac_trimmed.chars().take(3).collect();
                    f.parse::<u64>().unwrap_or(0)
                }
            };
            stamps.push(
                mm.trim().parse::<u64>().unwrap_or(0) * 60_000
                    + ss.trim().parse::<u64>().unwrap_or(0) * 1000
                    + frac_ms,
            );
            rest = after;
        }
        let text = rest.trim().to_string();
        if stamps.is_empty() || text.is_empty() {
            continue;
        }
        for t in stamps {
            let adj = (t as i64 + offset_ms).max(0) as u64;
            out.push((adj, text.clone()));
        }
    }
    out.sort_by_key(|(t, _)| *t);
    out.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    out
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(UA)
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())
}

async fn api_get(cl: &reqwest::Client, artist: &str, track: &str) -> Option<Value> {
    let url = format!(
        "{}/api/get?artist_name={}&track_name={}",
        ENDPOINT,
        urlencode(artist),
        urlencode(track)
    );
    let resp = cl.get(&url).send().await.ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    resp.json::<Value>().await.ok()
}

async fn api_search(cl: &reqwest::Client, q: &str) -> Vec<Value> {
    let url = format!("{}/api/search?q={}", ENDPOINT, urlencode(q));
    let Ok(resp) = cl.get(&url).send().await else {
        return Vec::new();
    };
    if resp.status().as_u16() != 200 {
        return Vec::new();
    }
    resp.json::<Vec<Value>>().await.unwrap_or_default()
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn j_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn j_f64(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(|x| x.as_f64()).unwrap_or(0.0)
}

fn duration_ok(resp: &Value, want: f64) -> bool {
    if want <= 0.0 {
        return true;
    }
    let d = j_f64(resp, "duration");
    d <= 0.0 || (d - want).abs() <= 12.0
}

fn duration_relaxed_ok(resp: &Value, want: f64) -> bool {
    if want <= 0.0 {
        return true;
    }
    let d = j_f64(resp, "duration");
    d <= 0.0 || (d - want).abs() <= 25.0
}

fn norm_t(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

fn artist_tokens(s: &str) -> Vec<String> {
    let cleaned = clean_artist(s);
    let mut out = Vec::new();
    for part in cleaned.split(|c: char| !c.is_alphanumeric()) {
        let low = part.trim().to_lowercase();
        if low.is_empty() {
            continue;
        }
        if matches!(
            low.as_str(),
            "feat" | "ft" | "featuring" | "and" | "the" | "with" | "x" | "vs" | "official" | "topic" | "vevo" | "music"
        ) {
            continue;
        }
        out.push(low);
    }
    out
}

pub(crate) fn artist_plausible(want_artist: &str, resp: &Value) -> bool {
    let want_clean = clean_artist(want_artist);
    if want_clean.is_empty() {
        return true;
    }
    let got_raw = j_str(resp, "artistName");
    if got_raw.trim().is_empty() {
        return false;
    }
    let got_clean = clean_artist(&got_raw);
    let w = norm_t(&want_clean);
    let g = norm_t(&got_clean);
    if w.is_empty() || g.is_empty() {
        return false;
    }
    if w == g {
        return true;
    }
    let min_len = w.len().min(g.len());
    if min_len >= 3 && (w.contains(&g) || g.contains(&w)) {
        return true;
    }
    let wt = artist_tokens(&want_clean);
    let gt = artist_tokens(&got_clean);
    if wt.is_empty() || gt.is_empty() {
        return false;
    }
    let overlap = wt
        .iter()
        .filter(|t| gt.iter().any(|g_tok| g_tok == *t))
        .count();
    overlap * 2 >= wt.len()
}

fn title_plausible(want: &str, resp: &Value) -> bool {
    let got = j_str(resp, "trackName");
    if got.is_empty() {
        return true;
    }
    let w = norm_t(want);
    let g = norm_t(&got);
    if w.is_empty() || g.is_empty() {
        return true;
    }
    w.contains(&g) || g.contains(&w)
}

fn has_synced(resp: &Value) -> bool {
    !j_str(resp, "syncedLyrics").is_empty()
}

fn pick_from_search(
    list: &[Value],
    want: f64,
    want_title: &str,
    want_artist: &str,
) -> Option<Value> {
    let plausible = |v: &Value| title_plausible(want_title, v) && artist_plausible(want_artist, v);
    if let Some(v) = list
        .iter()
        .find(|v| has_synced(v) && duration_ok(v, want) && plausible(v))
    {
        return Some(v.clone());
    }
    if let Some(v) = list
        .iter()
        .find(|v| !j_str(v, "plainLyrics").is_empty() && duration_ok(v, want) && plausible(v))
    {
        return Some(v.clone());
    }
    if let Some(v) = list
        .iter()
        .find(|v| has_synced(v) && duration_relaxed_ok(v, want) && plausible(v))
    {
        return Some(v.clone());
    }
    list.iter()
        .find(|v| !j_str(v, "plainLyrics").is_empty() && duration_relaxed_ok(v, want) && plausible(v))
        .cloned()
}

fn build_result(key: String, resp: &Value) -> LrcResult {
    let synced_raw = j_str(resp, "syncedLyrics");
    let plain = j_str(resp, "plainLyrics");
    let instrumental = resp
        .get("instrumental")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let lines: Vec<LrcLine> = parse_lrc(&synced_raw)
        .into_iter()
        .map(|(t_ms, text)| LrcLine { t_ms, text })
        .collect();
    let status = if instrumental {
        "instrumental"
    } else if !lines.is_empty() {
        "synced"
    } else if !plain.is_empty() {
        "plain"
    } else {
        "not-found"
    }
    .to_string();

    LrcResult {
        key,
        status: status.clone(),
        lines,
        plain: if status == "plain" { Some(plain) } else { None },
        track_name: j_str(resp, "trackName"),
        artist_name: j_str(resp, "artistName"),
    }
}

pub async fn fetch_lyrics(
    key: String,
    raw_title: &str,
    raw_artist: &str,
    want_dur: f64,
) -> LrcResult {
    if raw_title.trim().is_empty() {
        return LrcResult {
            key,
            status: "no-track".to_string(),
            lines: Vec::new(),
            plain: None,
            track_name: String::new(),
            artist_name: String::new(),
        };
    }

    let mut title = raw_title.trim().to_string();
    let mut artist = clean_artist(raw_artist);

    let cleaned = clean_title(&title);
    if !cleaned.is_empty() && cleaned != title {
        title = cleaned;
    }
    if artist.is_empty() {
        let (a, t) = split_artist(&title);
        if !a.is_empty() {
            artist = clean_artist(&a);
            title = t;
        }
    }

    let cache_key = format!(
        "{}|{}|{}",
        artist.to_lowercase(),
        title.to_lowercase(),
        (want_dur * 10.0).round() as i64 / 10
    );
    if let Some(mut v) = cache_get(&cache_key) {
        v.key = key;
        return v;
    }

    let cl = match client() {
        Ok(c) => c,
        Err(_) => {
            return LrcResult {
                key,
                status: "error".to_string(),
                lines: Vec::new(),
                plain: None,
                track_name: title,
                artist_name: artist,
            }
        }
    };

    let mut found: Option<Value> = None;

    if !artist.is_empty() {
        if let Some(j) = api_get(&cl, &artist, &title).await {
            if (has_synced(&j)
                || j.get("instrumental")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false))
                && duration_ok(&j, want_dur)
                && title_plausible(&title, &j)
                && artist_plausible(&artist, &j)
            {
                found = Some(j);
            }
        }
    }

    if found.is_none() {
        let (a2, t2) = split_artist(&title);
        let a2_clean = clean_artist(&a2);
        if !a2_clean.is_empty() && a2_clean != artist {
            if let Some(j) = api_get(&cl, &a2_clean, &t2).await {
                if (has_synced(&j)
                    || j.get("instrumental")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false))
                    && duration_ok(&j, want_dur)
                    && title_plausible(&t2, &j)
                    && artist_plausible(&a2_clean, &j)
                {
                    found = Some(j);
                }
            }
        }
    }

    if found.is_none() {
        if !artist.is_empty() {
            let list = api_search(&cl, &format!("{} {}", artist, title)).await;
            if let Some(j) = pick_from_search(&list, want_dur, &title, &artist) {
                found = Some(j);
            }
        }
        if found.is_none() {
            let list = api_search(&cl, &title).await;
            if let Some(j) = pick_from_search(&list, want_dur, &title, &artist) {
                found = Some(j);
            }
        }
    }

    if found.is_none() && !artist.is_empty() {
        if let Some(j) = api_get(&cl, &artist, &title).await {
            if has_synced(&j)
                && duration_relaxed_ok(&j, want_dur)
                && title_plausible(&title, &j)
                && artist_plausible(&artist, &j)
            {
                found = Some(j);
            }
        }
    }

    let res = match found {
        Some(j) => build_result(key, &j),
        None => LrcResult {
            key,
            status: "not-found".to_string(),
            lines: Vec::new(),
            plain: None,
            track_name: title,
            artist_name: artist,
        },
    };
    cache_put(cache_key, res.clone());
    res
}

fn art_cache() -> &'static Mutex<HashMap<String, Option<(Vec<u8>, Option<(u8, u8, u8)>)>>> {
    static CELL: OnceLock<Mutex<HashMap<String, Option<(Vec<u8>, Option<(u8, u8, u8)>)>>>> =
        OnceLock::new();
    CELL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn compute_art_tint(bytes: &[u8]) -> Option<(u8, u8, u8)> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = img.resize_exact(12, 12, image::imageops::FilterType::Triangle);
    let rgba = small.to_rgba8();
    let (mut sr, mut sg, mut sb, mut cnt) = (0u64, 0u64, 0u64, 0u64);
    for p in rgba.pixels() {
        if p[3] > 32 {
            sr += p[0] as u64;
            sg += p[1] as u64;
            sb += p[2] as u64;
            cnt += 1;
        }
    }
    if cnt == 0 {
        return None;
    }
    Some((
        (sr / cnt).min(255) as u8,
        (sg / cnt).min(255) as u8,
        (sb / cnt).min(255) as u8,
    ))
}

fn norm_tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .filter(|w| w.len() >= 2)
        .map(str::to_string)
        .collect()
}

fn token_overlap_ratio(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let hits = a.iter().filter(|t| b.iter().any(|u| u == *t || u.contains(t.as_str()) || t.contains(u.as_str()))).count();
    hits as f32 / a.len().max(1) as f32
}

/// Picks the best matching studio album cover URL (`800x800bb.jpg`) from an iTunes Search JSON array,
/// rejecting mismatched artists/tracks so random YouTube videos never get wrong artwork.
pub fn pick_best_itunes_artwork(results: &[Value], q_title: &str, q_artist: &str) -> Option<String> {
    let qt = norm_tokens(q_title);
    let qa = norm_tokens(q_artist);
    if qt.is_empty() {
        return None;
    }
    let mut best: Option<(f32, String)> = None;
    for item in results {
        let track = item.get("trackName").and_then(|v| v.as_str()).unwrap_or("");
        let artist = item.get("artistName").and_then(|v| v.as_str()).unwrap_or("");
        let art_url = item
            .get("artworkUrl100")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if art_url.is_empty() {
            continue;
        }
        let tt = norm_tokens(track);
        let ta = norm_tokens(artist);
        let title_score = token_overlap_ratio(&qt, &tt);
        if title_score < 0.65 {
            continue;
        }
        let artist_score = if qa.is_empty() {
            0.5
        } else {
            token_overlap_ratio(&qa, &ta).max(token_overlap_ratio(&ta, &qa))
        };
        if !qa.is_empty() && artist_score < 0.50 {
            continue;
        }
        let total = title_score * 2.0 + artist_score * 2.2;
        if best.as_ref().is_none_or(|(s, _)| total > *s) {
            let hd_url = art_url
                .replace("100x100bb.", "800x800bb.")
                .replace("100x100.", "800x800.");
            best = Some((total, hd_url));
        }
    }
    best.map(|(_, u)| u)
}

/// Asynchronously fetches studio-quality `800x800` album artwork for the current track via iTunes Search.
/// Bounded in-memory cache guarantees zero repeat requests for the same song.
pub async fn fetch_hd_artwork(
    track_key: String,
    raw_title: &str,
    raw_artist: &str,
) -> Option<(Vec<u8>, Option<(u8, u8, u8)>)> {
    if let Ok(guard) = art_cache().lock() {
        if let Some(cached) = guard.get(&track_key) {
            return cached.clone();
        }
    }

    let cleaned_t = clean_title(raw_title);
    let (split_a, split_t) = split_artist(&cleaned_t);
    let artist = if !split_a.is_empty() {
        clean_artist(&split_a)
    } else {
        clean_artist(raw_artist)
    };
    let title = if !split_a.is_empty() {
        split_t
    } else {
        cleaned_t
    };

    if title.trim().len() < 2 {
        return None;
    }
    let term = if artist.is_empty() {
        title.clone()
    } else {
        format!("{} {}", artist, title)
    };

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .user_agent(UA)
        .build()
        .ok()?;

    let mut result: Option<(Vec<u8>, Option<(u8, u8, u8)>)> = None;
    let search_url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&limit=6",
        urlencode(&term)
    );
    if let Ok(resp) = client.get(&search_url).send().await {
        if resp.status().is_success() {
            if let Ok(json) = resp.json::<Value>().await {
                if let Some(arr) = json.get("results").and_then(|v| v.as_array()) {
                    if let Some(hd_url) = pick_best_itunes_artwork(arr, &title, &artist) {
                        if let Ok(img_resp) = client.get(&hd_url).send().await {
                            if img_resp.status().is_success() {
                                if let Ok(bytes) = img_resp.bytes().await {
                                    let vec = bytes.to_vec();
                                    if vec.len() >= 6_000 && vec.len() <= 3 * 1024 * 1024 {
                                        let tint = compute_art_tint(&vec);
                                        result = Some((vec, tint));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(mut guard) = art_cache().lock() {
        if guard.len() >= 20 {
            guard.clear();
        }
        guard.insert(track_key, result.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_titles_mixed_brackets_no_panic() {
        assert_eq!(
            clean_title("Artist - Lagu (Official Audio) [HD]"),
            "Artist - Lagu"
        );
        assert_eq!(clean_title("Lagu [Official (HD) Video]"), "Lagu");
        assert_eq!(
            clean_title("Tulus - Ruang Sendiri (Official Music Video)"),
            "Tulus - Ruang Sendiri"
        );
        assert_eq!(
            clean_title("Nadin Amizah - Bertaut [Official Lyric Video]"),
            "Nadin Amizah - Bertaut"
        );
        assert_eq!(
            clean_title("Coldplay - Yellow (Official Video) HD"),
            "Coldplay - Yellow"
        );
        assert_eq!(clean_title("Song | Live Session"), "Song");
    }

    #[test]
    fn parses_lrc_including_non_ascii() {
        let lrc = "[ar:X]\n[♪]\n[00:13.24] Baris satu\n[01:02.5] Baris dua\n[00:13.24] Baris satu\n[02:00] Baris tiga";
        let lines = parse_lrc(lrc);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], (13_240, "Baris satu".into()));
        assert_eq!(lines[1], (62_500, "Baris dua".into()));
        assert_eq!(lines[2], (120_000, "Baris tiga".into()));
    }

    #[test]
    fn clean_artist_strips_youtube_topic_and_vevo() {
        assert_eq!(clean_artist("Alkateri - Topic"), "Alkateri");
        assert_eq!(clean_artist("Hindia – Topic"), "Hindia");
        assert_eq!(clean_artist("Nadin Amizah Official"), "Nadin Amizah");
        assert_eq!(clean_artist("Tulus VEVO"), "Tulus");
        assert_eq!(clean_artist("TulusVEVO"), "Tulus");
    }

    #[test]
    fn search_picker_rejects_foreign_artist_mismatch_and_picks_real_artist() {
        let turkish = serde_json::json!({
            "trackName": "Zaman",
            "artistName": "Hayko Cepkin",
            "duration": 240.0,
            "syncedLyrics": "[00:05.00] Bir gun olsun unutunca"
        });
        let turkish_same_dur = serde_json::json!({
            "trackName": "Zaman",
            "artistName": "Sezen Aksu",
            "duration": 351.0,
            "syncedLyrics": "[00:05.00] Disimda kaliyorsun"
        });
        assert!(pick_from_search(&[turkish.clone(), turkish_same_dur.clone()], 351.0, "Zaman", "Alkateri - Topic").is_none());

        let indonesian = serde_json::json!({
            "trackName": "Zaman",
            "artistName": "Alkateri",
            "duration": 352.0,
            "syncedLyrics": "[00:10.00] Lirik yang benar"
        });
        let picked = pick_from_search(&[turkish, indonesian], 351.0, "Zaman", "Alkateri - Topic")
            .expect("must match Alkateri track");
        assert_eq!(picked["artistName"], "Alkateri");
    }

    #[test]
    fn picks_hd_itunes_artwork_for_matching_track_and_rejects_mismatch() {
        let wrong = serde_json::json!({
            "trackName": "Stuck With U",
            "artistName": "Ariana Grande",
            "artworkUrl100": "https://example.com/wrong/100x100bb.jpg"
        });
        let right = serde_json::json!({
            "trackName": "Stuck",
            "artistName": "LANY",
            "artworkUrl100": "https://example.com/lany/100x100bb.jpg"
        });
        assert_eq!(
            pick_best_itunes_artwork(&[wrong.clone(), right], "Stuck", "LANY"),
            Some("https://example.com/lany/800x800bb.jpg".to_string())
        );
        assert_eq!(
            pick_best_itunes_artwork(&[wrong], "Random Vlog #12", "Some Creator"),
            None
        );
    }
}

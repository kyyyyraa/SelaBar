//! DeskDive-inspired Vision-First UI target grounding cascade (without heavy VLX):
//! 1. Frame-hash + ROI GroundingCache (0 ms on repeated queries)
//! 2. Local Dexter-1 0.8B CUDA visual pointer (primary for UI controls, ~460–625 ms on 4 GB GPU)
//! 3. Scoped ROI Vision Cloud grounder (`norm1000` JSON, primary for visual regions / fallback for UI)
//! 4. Strict high-confidence UIA fallback ONLY when vision layers fail or are unavailable

use crate::backend::dexter;
use crate::backend::screen_ring::ScreenRingService;
use crate::backend::ui_auto::{ElementEntry, ElementTable};
use std::future::Future;

#[derive(Debug, Clone)]
pub struct GroundedTarget {
    pub x: i32,
    pub y: i32,
    pub rect: (i32, i32, i32, i32),
    pub elem_id: Option<u32>,
    pub tier: u8, // 1 = UIA fuzzy, 2 = fast choice model, 3 = Dexter / Vision cloud
    pub confidence: f32,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrdinalHint {
    Index(usize),
    Last,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoleHint {
    Button,
    Edit,
    Tab,
    Link,
    Menu,
    Checkbox,
}

impl RoleHint {
    fn matches(self, role: &str) -> bool {
        let r = role.to_ascii_lowercase();
        match self {
            RoleHint::Button => r.contains("button") || r.contains("split"),
            RoleHint::Edit => r.contains("edit") || r.contains("search") || r.contains("combo"),
            RoleHint::Tab => r.contains("tab"),
            RoleHint::Link => r.contains("link") || r.contains("hyper"),
            RoleHint::Menu => r.contains("menu"),
            RoleHint::Checkbox => r.contains("check") || r.contains("radio"),
        }
    }
}

fn is_stop_word(word: &str) -> bool {
    matches!(
        word,
        "di" | "ke"
            | "dan"
            | "yang"
            | "dari"
            | "pada"
            | "untuk"
            | "ini"
            | "itu"
            | "dengan"
            | "atau"
            | "adalah"
            | "sebuah"
            | "ada"
            | "nya"
            | "the"
            | "a"
            | "an"
            | "of"
            | "in"
            | "on"
            | "at"
            | "to"
            | "and"
            | "or"
            | "is"
            | "are"
            | "by"
            | "for"
            | "with"
            | "as"
            | "it"
            | "this"
            | "that"
            | "from"
    )
}

fn collect_raw_words(raw: &str) -> Vec<String> {
    raw.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect()
}

fn parse_query_hints(raw: &str) -> (Option<OrdinalHint>, Option<RoleHint>, Vec<String>) {
    let mut ordinal = None;
    let mut role = None;
    let mut content_tokens = Vec::new();
    let mut fallback_tokens = Vec::new();

    for word in collect_raw_words(raw) {
        match word.as_str() {
            "first" | "pertama" | "ke-1" | "ke1" | "1st" => {
                ordinal = Some(OrdinalHint::Index(0));
            }
            "second" | "kedua" | "ke-2" | "ke2" | "2nd" => {
                ordinal = Some(OrdinalHint::Index(1));
            }
            "third" | "ketiga" | "ke-3" | "ke3" | "3rd" => {
                ordinal = Some(OrdinalHint::Index(2));
            }
            "last" | "terakhir" => {
                ordinal = Some(OrdinalHint::Last);
            }
            "button" | "tombol" | "btn" => {
                role = Some(RoleHint::Button);
            }
            "edit" | "search" | "cari" | "kolom" | "input" | "field" => {
                role = Some(RoleHint::Edit);
                if matches!(word.as_str(), "search" | "cari")
                    && !content_tokens.iter().any(|t| t == &word)
                {
                    content_tokens.push(word);
                }
            }
            "tab" => {
                role = Some(RoleHint::Tab);
            }
            "link" | "tautan" => {
                role = Some(RoleHint::Link);
            }
            "menu" => {
                role = Some(RoleHint::Menu);
            }
            "checkbox" | "centang" => {
                role = Some(RoleHint::Checkbox);
            }
            _ => {
                if !fallback_tokens.iter().any(|t| t == &word) {
                    fallback_tokens.push(word.clone());
                }
                if !is_stop_word(&word) && !content_tokens.iter().any(|t| t == &word) {
                    content_tokens.push(word);
                }
            }
        }
    }

    let tokens = if content_tokens.is_empty() && role.is_none() {
        fallback_tokens
    } else {
        content_tokens
    };

    (ordinal, role, tokens)
}

fn is_media_or_diagram_word(w: &str) -> bool {
    matches!(
        w,
        "anatomi"
            | "anatomy"
            | "anatomical"
            | "ilustrasi"
            | "illustration"
            | "illustrated"
            | "diagram"
            | "sketsa"
            | "sketch"
            | "drawing"
            | "cross-section"
            | "poster"
            | "artwork"
            | "canvas"
            | "shutterstock"
            | "pratinjau"
            | "preview"
            | "grafik"
            | "chart"
            | "graph"
            | "mikroskop"
            | "microscope"
            | "xray"
            | "x-ray"
            | "rontgen"
            | "bagan"
            | "foto"
            | "photo"
            | "picture"
            | "image"
            | "gambar"
            | "figure"
            | "figur"
            | "humanoid"
            | "tubuh"
            | "body"
            | "vektor"
            | "vector"
            | "organ"
            | "organs"
            | "portrait"
            | "peta"
            | "map"
            | "legend"
    )
}

fn is_anatomy_subregion_word(w: &str) -> bool {
    matches!(
        w,
        "kepala"
            | "head"
            | "otak"
            | "brain"
            | "jantung"
            | "heart"
            | "paru"
            | "paru-paru"
            | "lung"
            | "lungs"
            | "hati"
            | "liver"
            | "ginjal"
            | "kidney"
            | "kidneys"
            | "lambung"
            | "stomach"
            | "usus"
            | "intestine"
            | "intestines"
            | "perut"
            | "abdomen"
            | "belly"
            | "dada"
            | "chest"
            | "leher"
            | "neck"
            | "bahu"
            | "shoulder"
            | "tengkorak"
            | "skull"
            | "wajah"
            | "face"
            | "tulang"
            | "bone"
            | "bones"
            | "rusuk"
            | "rib"
            | "ribs"
            | "hidung"
            | "nose"
            | "mulut"
            | "mouth"
            | "telinga"
            | "ear"
            | "ears"
            | "mata"
            | "eye"
            | "eyes"
            | "lengan"
            | "arm"
            | "tangan"
            | "hand"
            | "kaki"
            | "leg"
            | "foot"
            | "paha"
            | "thigh"
            | "lutut"
            | "knee"
            | "siku"
            | "elbow"
            | "jari"
            | "finger"
            | "panggul"
            | "pelvis"
            | "arteri"
            | "artery"
            | "vena"
            | "vein"
            | "otot"
            | "muscle"
            | "muscles"
            | "saraf"
            | "nerve"
            | "pankreas"
            | "pancreas"
            | "limpa"
            | "spleen"
            | "tiroid"
            | "thyroid"
            | "trakea"
            | "trachea"
            | "kerongkongan"
            | "esophagus"
            | "tenggorokan"
            | "throat"
            | "bladder"
    )
}

fn is_visual_spatial_word(w: &str) -> bool {
    matches!(
        w,
        "oval"
            | "round"
            | "peach"
            | "colored"
            | "berwarna"
            | "warna"
            | "menghadap"
            | "topmost"
            | "ujung"
            | "bagian"
            | "part"
            | "section"
            | "legend"
            | "axis"
            | "sumbu"
            | "curve"
            | "kurva"
            | "slice"
            | "top"
            | "bottom"
            | "upper"
            | "lower"
            | "center"
            | "middle"
            | "left"
            | "right"
            | "tengah"
            | "atas"
            | "bawah"
            | "samping"
            | "above"
            | "below"
            | "inside"
            | "dalam"
            | "pada"
            | "corner"
            | "peak"
            | "area"
    )
}

/// Returns `true` when `query` describes a visual sub-region inside an image, diagram,
/// illustration, anatomy drawing, photo, or chart (rather than a clickable UI control).
pub fn is_visual_region_query(query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    let (_, role_hint, tokens) = parse_query_hints(q);
    if role_hint.is_some() {
        return false;
    }
    let words = collect_raw_words(q);
    if words.is_empty() {
        return false;
    }

    let has_media = words.iter().any(|w| is_media_or_diagram_word(w));
    let has_organ = words.iter().any(|w| is_anatomy_subregion_word(w));
    let has_spatial = words.iter().any(|w| is_visual_spatial_word(w));

    if has_organ {
        return true;
    }
    has_media && (has_spatial || tokens.len() >= 4)
}

fn is_container_role(role: &str) -> bool {
    let r = role.to_ascii_lowercase();
    r.contains("image")
        || r == "img"
        || r.contains("graphic")
        || r.contains("document")
        || r.contains("pane")
        || r.contains("group")
        || r.contains("window")
        || r.contains("canvas")
}

fn is_giant_element(elem: &ElementEntry, table: &ElementTable) -> bool {
    let sw = table.screen_w.max(1) as i64;
    let sh = table.screen_h.max(1) as i64;
    let screen_area = sw * sh;
    let w = elem.rect.2.max(0) as i64;
    let h = elem.rect.3.max(0) as i64;
    let area = w * h;

    if is_container_role(&elem.role) && (area * 100 >= screen_area * 12 || (w >= 320 && h >= 240)) {
        return true;
    }
    area * 100 >= screen_area * 18 || (w * 2 >= sw && h * 3 >= sh)
}

fn is_disallowed_uia_match(elem: &ElementEntry, table: &ElementTable, raw_query: &str, role_hint: Option<RoleHint>) -> bool {
    if !is_giant_element(elem, table) {
        return false;
    }
    let name_l = elem.name.trim().to_ascii_lowercase();
    let q_l = raw_query.trim().to_ascii_lowercase();
    if is_container_role(&elem.role) {
        // Refuse giant Image/Document/Pane/Group/Canvas containers unless user explicitly
        // named the exact full title (and even then, never for visual sub-region queries).
        return !(role_hint.is_none() && !q_l.is_empty() && name_l == q_l);
    }
    // Giant Link/Button (e.g. Chrome wrapping an entire <img> inside an <a>) should only
    // match when the user gave an explicit matching role or exact title.
    if let Some(rh) = role_hint {
        if rh.matches(&elem.role) {
            return false;
        }
    }
    name_l != q_l
}

fn token_match_strength(haystack: &str, tok: &str) -> f32 {
    if haystack.is_empty() || tok.is_empty() {
        return 0.0;
    }
    let mut best = 0.0f32;
    for w in haystack.split(|c: char| !c.is_alphanumeric() && c != '-') {
        if w.is_empty() {
            continue;
        }
        if w == tok {
            return 1.0;
        }
        if tok.len() >= 4 && w.starts_with(tok) {
            best = best.max(0.75);
        }
    }
    if best == 0.0 && tok.len() >= 5 && haystack.contains(tok) {
        return 0.55;
    }
    best
}

fn score_element(elem: &ElementEntry, query_clean: &str, role_hint: Option<RoleHint>, tokens: &[String]) -> f32 {
    let name_l = elem.name.trim().to_ascii_lowercase();
    let aid_l = elem.automation_id.trim().to_ascii_lowercase();
    let help_l = elem.help_text.trim().to_ascii_lowercase();

    let mut score = 0.0f32;

    if !tokens.is_empty() {
        let mut matched = 0usize;
        let mut tok_sum = 0.0f32;
        for tok in tokens {
            let ns = token_match_strength(&name_l, tok);
            let as_ = token_match_strength(&aid_l, tok) * 0.72;
            let hs = token_match_strength(&help_l, tok) * 0.56;
            let s = ns.max(as_).max(hs);
            if s > 0.0 {
                matched += 1;
                tok_sum += s;
            }
        }
        if matched == 0 {
            score = 0.0;
        } else {
            let mean_strength = tok_sum / tokens.len() as f32;
            let overlap = matched as f32 / tokens.len() as f32;
            score = mean_strength * 0.55 + overlap * 0.45;
            if !query_clean.is_empty() && name_l == query_clean {
                score = 1.0;
            } else if !query_clean.is_empty() && query_clean.len() >= 4 && name_l.contains(query_clean) {
                score = score.max(0.84);
            } else if !query_clean.is_empty()
                && query_clean.len() >= 4
                && (aid_l.contains(query_clean) || help_l.contains(query_clean))
            {
                score = score.max(0.68);
            }
        }
    } else if role_hint.is_some() {
        // Role-only query like "tombol pertama" or "second tab"
        score = if role_hint.unwrap().matches(&elem.role) {
            0.60
        } else {
            0.0
        };
    }

    if let Some(rh) = role_hint {
        if rh.matches(&elem.role) && score > 0.0 {
            score += 0.18;
        }
    }

    if !elem.enabled {
        score *= 0.6;
    }

    score.clamp(0.0, 1.0)
}

fn target_from_elem(elem: &ElementEntry, tier: u8, confidence: f32, source: &str) -> GroundedTarget {
    GroundedTarget {
        x: elem.cx,
        y: elem.cy,
        rect: elem.rect,
        elem_id: Some(elem.id),
        tier,
        confidence,
        source: source.to_string(),
    }
}

/// Clamps a `(x, y, w, h)` bounding box to `screen_rect` `(sx, sy, sw, sh)`.
/// Returns `None` if the screen rect or clamped box is empty / degenerate (< 4 px).
pub fn clamp_bbox_to_screen(
    rect: (i32, i32, i32, i32),
    screen_rect: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (sx, sy, sw, sh) = screen_rect;
    let (x, y, w, h) = rect;
    if sw <= 0 || sh <= 0 || w <= 0 || h <= 0 {
        return None;
    }
    let sx_end = sx.saturating_add(sw);
    let sy_end = sy.saturating_add(sh);
    let x0 = x.clamp(sx, sx_end);
    let y0 = y.clamp(sy, sy_end);
    let x1 = x.saturating_add(w).clamp(sx, sx_end);
    let y1 = y.saturating_add(h).clamp(sy, sy_end);
    let cw = x1 - x0;
    let ch = y1 - y0;
    if cw < 4 || ch < 4 {
        return None;
    }
    Some((x0, y0, cw, ch))
}

/// Tier 1: Local UIA fuzzy match with Indonesian/English ordinal and role support.
/// Rejects visual sub-region queries and giant image/container matches.
pub fn match_uia_fuzzy(query: &str, table: &ElementTable) -> Option<GroundedTarget> {
    let q = query.trim();
    if q.is_empty() || table.elements.is_empty() || is_visual_region_query(q) {
        return None;
    }

    let (ordinal, role_hint, tokens) = parse_query_hints(q);
    let query_clean = tokens.join(" ");

    let mut scored: Vec<(&ElementEntry, f32)> = table
        .elements
        .iter()
        .filter(|el| !is_disallowed_uia_match(el, table, q, role_hint))
        .map(|el| (el, score_element(el, &query_clean, role_hint, &tokens)))
        .filter(|(_, s)| *s >= 0.35)
        .collect();

    if scored.is_empty() {
        return None;
    }

    if let Some(ord) = ordinal {
        // Group near-top candidates and pick by reading order (top-to-bottom, left-to-right).
        let best_score = scored
            .iter()
            .map(|(_, s)| *s)
            .fold(0.0f32, f32::max);
        let floor = (best_score - 0.25).max(0.35);
        scored.retain(|(_, s)| *s >= floor);
        scored.sort_by_key(|(el, _)| (el.cy / 16, el.cx));

        let picked = match ord {
            OrdinalHint::Index(i) => scored.get(i),
            OrdinalHint::Last => scored.last(),
        };
        if let Some(&(el, s)) = picked {
            return Some(target_from_elem(el, 1, s, "uia_fuzzy"));
        }
        return None;
    }

    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let (best_el, best_score) = scored[0];
    if best_score < 0.50 {
        return None;
    }
    Some(target_from_elem(best_el, 1, best_score, "uia_fuzzy"))
}

fn normalized_label(s: &str) -> String {
    // "Save (Ctrl+S)" and "Save" are the same button.
    let head = s.split(" (").next().unwrap_or(s);
    let head = if head.trim().is_empty() { s } else { head };
    head.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Visible, enabled controls whose label is exactly the query, one per position.
pub fn exact_label_matches(query: &str, table: &ElementTable) -> Vec<GroundedTarget> {
    let whole = normalized_label(query);
    if whole.is_empty() || is_visual_region_query(query) {
        return Vec::new();
    }
    let (ordinal, role_hint, tokens) = parse_query_hints(query);
    if ordinal.is_some() {
        return Vec::new();
    }
    let core = normalized_label(&tokens.join(" "));
    let mut out: Vec<GroundedTarget> = Vec::new();
    for el in table.elements.iter().filter(|e| e.enabled && !e.is_password) {
        let name = normalized_label(&el.name);
        let role_ok = role_hint.is_none_or(|r| r.matches(&el.role));
        if name.is_empty() || !(name == whole || (role_ok && name == core)) {
            continue;
        }
        if is_disallowed_uia_match(el, table, query, role_hint)
            || out.iter().any(|t| (t.x - el.cx).abs() <= 8 && (t.y - el.cy).abs() <= 8)
        {
            continue;
        }
        out.push(target_from_elem(el, 1, 1.0, "uia_exact"));
    }
    out
}

fn rect_has(r: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3
}

/// Corrects a visual hit with what the app says is on screen. Dexter always returns some point,
/// also when the target is not there, so its answer alone is not proof.
pub fn reconcile_with_uia(query: &str, hit: GroundedTarget, table: &ElementTable) -> GroundedTarget {
    if hit.tier == 1 {
        return hit;
    }
    let near = |t: &GroundedTarget| (t.x - hit.x).abs() + (t.y - hit.y).abs();
    if let Some(best) = exact_label_matches(query, table).into_iter().min_by_key(near) {
        return best;
    }
    let Some(like) = match_uia_fuzzy(query, table).filter(|t| t.confidence >= 0.84) else {
        return hit;
    };
    let inside = rect_has(like.rect, hit.x, hit.y);
    let small = like.rect.2 <= 420 && like.rect.3 <= 160;
    if (inside && small) || (!inside && hit.source == "dexter") {
        return GroundedTarget { source: "uia_label".to_string(), ..like };
    }
    hit
}

/// True when the control under the point has a label that shares no word with the query.
pub fn label_contradicts(query: &str, label: &str) -> bool {
    let (_, _, tokens) = parse_query_hints(query);
    let label = normalized_label(label);
    !tokens.is_empty()
        && !label.is_empty()
        && !tokens.iter().any(|t| token_match_strength(&label, t) > 0.0)
}

fn top_candidates(table: &ElementTable, query: &str, limit: usize) -> Vec<ElementEntry> {
    let (_, role_hint, tokens) = parse_query_hints(query);
    let query_clean = tokens.join(" ");

    let mut scored: Vec<(ElementEntry, f32)> = table
        .elements
        .iter()
        .filter(|el| !is_disallowed_uia_match(el, table, query, role_hint))
        .cloned()
        .map(|el| {
            let s = score_element(&el, &query_clean, role_hint, &tokens);
            (el, s)
        })
        .collect();

    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .take(limit)
        .map(|(el, _)| el)
        .collect()
}

/// Grounds a visual region (photo/diagram/anatomy sub-region or arbitrary screen region)
/// directly to a tight screen-pixel bounding box `(x, y, w, h)` via Vision Cloud,
/// bypassing UIA fuzzy matching and Dexter-1 0.8B GUI button pointing.
///
/// When `roi` is provided (DeskDive `ScopedQuery` pattern), crops directly to that region
/// at high resolution (max 1280px edge), queries Vision Cloud on the crop, and translates
/// the resulting bbox back into absolute physical screen coordinates.
pub async fn resolve_visual_bbox<FBox, FutBox>(
    query: &str,
    screen_ring: &ScreenRingService,
    vision_bbox: FBox,
) -> Option<GroundedTarget>
where
    FBox: FnOnce(Vec<u8>, i32, i32, String) -> FutBox,
    FutBox: Future<Output = Option<(i32, i32, i32, i32)>>,
{
    resolve_visual_bbox_in_roi(query, screen_ring, None, vision_bbox).await
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct GroundingCacheKey {
    frame_hash: u64,
    w: u32,
    h: u32,
    query: String,
    roi: (i32, i32, i32, i32),
}

static GROUNDING_CACHE: std::sync::OnceLock<
    std::sync::Mutex<std::collections::VecDeque<(GroundingCacheKey, GroundedTarget)>>,
> = std::sync::OnceLock::new();

static DEXTER_MISS_RING: std::sync::OnceLock<
    std::sync::Mutex<std::collections::VecDeque<(String, std::time::Instant)>>,
> = std::sync::OnceLock::new();

const DEXTER_MISS_TTL_SECS: u64 = 25;

fn grounding_cache(
) -> &'static std::sync::Mutex<std::collections::VecDeque<(GroundingCacheKey, GroundedTarget)>> {
    GROUNDING_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::new()))
}

fn dexter_miss_ring(
) -> &'static std::sync::Mutex<std::collections::VecDeque<(String, std::time::Instant)>> {
    DEXTER_MISS_RING.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::new()))
}

/// Evicts any cached grounding coordinates for `query` (e.g. after a click/type returned
/// `[layar belum berubah]`) so retries never re-click the exact same wrong pixel.
pub fn invalidate_query_cache(query: &str) {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return;
    }
    if let Ok(mut guard) = grounding_cache().lock() {
        guard.retain(|(k, _)| k.query != q);
    }
}

/// Marks `query` as recently missed by Dexter-1 0.8B so the immediate retry skips Dexter-1
/// and escalates directly to Vision Cloud + UIA instead of looping on Dexter-1.
pub fn record_dexter_miss(query: &str) {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return;
    }
    invalidate_query_cache(&q);
    if let Ok(mut guard) = dexter_miss_ring().lock() {
        let now = std::time::Instant::now();
        guard.retain(|(k, ts)| k != &q && ts.elapsed() < std::time::Duration::from_secs(DEXTER_MISS_TTL_SECS));
        guard.push_back((q, now));
        while guard.len() > 24 {
            guard.pop_front();
        }
    }
}

pub fn should_skip_dexter_recent(query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return false;
    }
    let Ok(mut guard) = dexter_miss_ring().lock() else {
        return false;
    };
    let ttl = std::time::Duration::from_secs(DEXTER_MISS_TTL_SECS);
    guard.retain(|(_, ts)| ts.elapsed() < ttl);
    guard.iter().any(|(k, _)| k == &q)
}

fn is_editable_uia_role(role: &str) -> bool {
    let r = role.to_ascii_lowercase();
    r.contains("edit")
        || r.contains("search")
        || r.contains("combo")
        || r.contains("textbox")
        || r == "document"
}

fn is_generic_composer_query(q_low: &str) -> bool {
    const HINTS: &[&str] = &[
        "type a message",
        "write a message",
        "message",
        "pesan",
        "ketik pesan",
        "chat",
        "balas",
        "reply",
        "ask anything",
        "tanya",
        "input",
        "composer",
        "prompt",
    ];
    HINTS.iter().any(|h| q_low.contains(h))
}

/// High-precision UIA lookup specifically for `action="type"` targets (`Edit` / `Search` / `Document`).
/// Prevents Dexter-1 0.8B from clicking chat wallpaper or the far-right Microphone icon when an
/// exact editable text box exists in the active window's UIA tree.
pub fn match_uia_edit_target(query: &str, table: &ElementTable) -> Option<GroundedTarget> {
    let q = query.trim();
    if q.is_empty() || table.elements.is_empty() || is_visual_region_query(q) {
        return None;
    }
    let q_low = q.to_ascii_lowercase();
    let (_, _, tokens) = parse_query_hints(q);
    let query_clean = tokens.join(" ");

    let mut editable: Vec<(&ElementEntry, f32)> = table
        .elements
        .iter()
        .filter(|el| el.enabled && is_editable_uia_role(&el.role) && el.rect.2 >= 40 && el.rect.3 >= 16)
        .filter(|el| {
            // Reject giant full-page web Document wrappers (>50% screen height) that aren't composers.
            let sh = table.screen_h.max(1);
            !(el.role.eq_ignore_ascii_case("document") && el.rect.3 * 2 > sh)
        })
        .map(|el| {
            let mut s = score_element(el, &query_clean, Some(RoleHint::Edit), &tokens);
            // Boost exact placeholder / help_text / name containment for chat boxes like "Type a message"
            let name_l = el.name.trim().to_ascii_lowercase();
            let help_l = el.help_text.trim().to_ascii_lowercase();
            if !name_l.is_empty() && (name_l.contains(&q_low) || q_low.contains(&name_l)) {
                s = s.max(0.92);
            } else if !help_l.is_empty() && (help_l.contains(&q_low) || q_low.contains(&help_l)) {
                s = s.max(0.88);
            }
            (el, s)
        })
        .collect();

    if editable.is_empty() {
        return None;
    }
    editable.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let (best_el, best_score) = editable[0];
    if best_score >= 0.62 {
        return Some(target_from_elem(best_el, 1, best_score, "uia_edit"));
    }

    // Fallback for generic chat composer queries ("Type a message", "Ask anything..."):
    // pick the widest bottom-half Edit box (excluding top search bars), which is where
    // ZapFast, WhatsApp, Discord, Telegram, and Antigravity place their message input!
    if is_generic_composer_query(&q_low) {
        let sh = table.screen_h.max(1);
        let bottom_edits: Vec<&ElementEntry> = editable
            .iter()
            .map(|(el, _)| *el)
            .filter(|el| el.cy >= (sh * 55) / 100 && el.rect.2 >= 140)
            .filter(|el| {
                let nl = el.name.to_ascii_lowercase();
                !nl.contains("search") && !nl.contains("cari") && !nl.contains("filter")
            })
            .collect();
        if let Some(el) = bottom_edits.into_iter().max_by_key(|el| (el.cy / 40, el.rect.2)) {
            return Some(target_from_elem(el, 1, 0.78, "uia_edit_composer"));
        }
    }
    None
}

fn hash_bytes_fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn cache_lookup(key: &GroundingCacheKey) -> Option<GroundedTarget> {
    let guard = grounding_cache().lock().ok()?;
    guard.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

fn cache_insert(key: GroundingCacheKey, val: GroundedTarget) {
    if let Ok(mut guard) = grounding_cache().lock() {
        guard.retain(|(k, _)| k != &key);
        guard.push_back((key, val));
        while guard.len() > 64 {
            guard.pop_front();
        }
    }
}

/// Maps a bbox returned inside a cropped `roi` `(rx, ry, rw, rh)` back into absolute screen pixels.
pub fn map_roi_bbox_to_screen(
    local_rect: (i32, i32, i32, i32),
    roi_rect: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (rx, ry, rw, rh) = roi_rect;
    let abs = (rx + local_rect.0, ry + local_rect.1, local_rect.2, local_rect.3);
    clamp_bbox_to_screen(abs, (rx, ry, rw, rh))
}

/// Finds the best visible `Image` / `Canvas` / `Graphic` media container inside the active window
/// to automatically crop anatomy diagrams, photos, and charts before Vision Cloud localization
/// (inspired by DeskDive `ScopedQuery` ROI grounding).
pub fn find_best_media_roi(table: &ElementTable) -> Option<(i32, i32, i32, i32)> {
    let sw = table.screen_w.max(1) as i64;
    let sh = table.screen_h.max(1) as i64;
    let screen_area = sw * sh;
    let mut best: Option<(i64, (i32, i32, i32, i32))> = None;

    for el in &table.elements {
        let r = el.role.to_ascii_lowercase();
        let is_media = r.contains("image")
            || r == "img"
            || r.contains("graphic")
            || r.contains("canvas");
        if !is_media {
            continue;
        }
        let (x, y, w, h) = el.rect;
        if w < 180 || h < 180 {
            continue;
        }
        let area = (w as i64) * (h as i64);
        // Must occupy between 6% and 96% of the screen so we skip tiny icons and full-screen roots.
        if area * 100 < screen_area * 6 || area * 100 > screen_area * 96 {
            continue;
        }
        let clamped = match clamp_bbox_to_screen((x, y, w, h), (0, 0, table.screen_w, table.screen_h)) {
            Some(c) => c,
            None => continue,
        };
        if best.map(|(ba, _)| area > ba).unwrap_or(true) {
            best = Some((area, clamped));
        }
    }

    best.map(|(_, rect)| {
        // Add a modest 16px safety pad so cropped edges/limbs aren't clipped.
        let pad = 16;
        let (x, y, w, h) = rect;
        let px = (x - pad).max(0);
        let py = (y - pad).max(0);
        let pr = (x + w + pad).min(table.screen_w);
        let pb = (y + h + pad).min(table.screen_h);
        (px, py, (pr - px).max(1), (pb - py).max(1))
    })
}

pub async fn resolve_visual_bbox_in_roi<FBox, FutBox>(
    query: &str,
    screen_ring: &ScreenRingService,
    roi: Option<(i32, i32, i32, i32)>,
    vision_bbox: FBox,
) -> Option<GroundedTarget>
where
    FBox: FnOnce(Vec<u8>, i32, i32, String) -> FutBox,
    FutBox: Future<Output = Option<(i32, i32, i32, i32)>>,
{
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let frame = if let Some(r) = roi {
        crate::backend::screen_ring::capture_region_jpeg(r, 1280)
            .or_else(|| screen_ring.capture_now_if_stale(1200))?
    } else {
        screen_ring.capture_now_if_stale(1200)?
    };
    let screen_rect = (frame.screen_x, frame.screen_y, frame.screen_w, frame.screen_h);
    let cache_key = GroundingCacheKey {
        frame_hash: hash_bytes_fnv1a(&frame.jpeg_bytes),
        w: frame.width,
        h: frame.height,
        query: q.to_ascii_lowercase(),
        roi: screen_rect,
    };
    if let Some(hit) = cache_lookup(&cache_key) {
        crate::backend::logfile::append(&format!(
            "[grounding] cache=hit source=vision_bbox query={:?} roi={:?} xy=({},{})",
            q, screen_rect, hit.x, hit.y
        ));
        return Some(hit);
    }

    let raw_rect = vision_bbox(
        frame.jpeg_bytes,
        frame.screen_w,
        frame.screen_h,
        q.to_string(),
    )
    .await?;
    let (bx, by, bw, bh) = map_roi_bbox_to_screen(raw_rect, screen_rect)?;
    let cx = bx + bw / 2;
    let cy = by + bh / 2;

    crate::backend::logfile::append(&format!(
        "[grounding] tier=3 source=vision_bbox roi={} query={:?} rect=({},{},{},{}) xy=({},{})",
        roi.is_some(),
        q,
        bx,
        by,
        bw,
        bh,
        cx,
        cy
    ));
    let target = GroundedTarget {
        x: cx,
        y: cy,
        rect: (bx, by, bw, bh),
        elem_id: None,
        tier: 3,
        confidence: if roi.is_some() { 0.88 } else { 0.82 },
        source: if roi.is_some() {
            "vision_bbox_roi".to_string()
        } else {
            "vision_bbox".to_string()
        },
    };
    cache_insert(cache_key, target.clone());
    Some(target)
}

/// DeskDive Vision-First grounding cascade (excluding heavy VLX):
/// 1. Frame-hash + ROI GroundingCache (0 ms)
/// 2. Primary: Local Dexter-1 0.8B CUDA visual pointer (when enabled & not a visual diagram sub-region)
/// 3. Secondary: Scoped ROI Vision Cloud grounder (`norm1000` JSON)
/// 4. Last-resort fallback ONLY: Strict high-confidence UIA (`>= 0.82`) -> Fast choice model.
#[allow(clippy::too_many_arguments)]
pub async fn resolve_target<FChoose, FutChoose, FVis, FutVis>(
    query: &str,
    table: &ElementTable,
    screen_ring: &ScreenRingService,
    dexter_enabled: bool,
    dexter_url: &str,
    dexter_api_key: &str,
    fast_choose: FChoose,
    vision_ground: FVis,
) -> Option<GroundedTarget>
where
    FChoose: FnOnce(String, Vec<String>) -> FutChoose,
    FutChoose: Future<Output = Option<usize>>,
    FVis: FnOnce(Vec<u8>, i32, i32, String) -> FutVis,
    FutVis: Future<Output = Option<(i32, i32)>>,
{
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let visual_region = is_visual_region_query(q);
    if visual_region {
        crate::backend::logfile::append(&format!(
            "[grounding] route=vision_direct query={:?} reason=visual_region",
            q
        ));
    }

    // 1. Capture fresh physical-pixel screen frame & check GroundingCache first.
    let frame_opt = screen_ring.capture_now_if_stale(1200);
    let mut cache_key_opt: Option<GroundingCacheKey> = None;
    if let Some(ref frame) = frame_opt {
        let screen_rect = (frame.screen_x, frame.screen_y, frame.screen_w, frame.screen_h);
        let key = GroundingCacheKey {
            frame_hash: hash_bytes_fnv1a(&frame.jpeg_bytes),
            w: frame.width,
            h: frame.height,
            query: q.to_ascii_lowercase(),
            roi: screen_rect,
        };
        if let Some(hit) = cache_lookup(&key) {
            crate::backend::logfile::append(&format!(
                "[grounding] cache=hit source={} query={:?} xy=({},{})",
                hit.source, q, hit.x, hit.y
            ));
            return Some(hit);
        }
        cache_key_opt = Some(key);
    }

    // 2. Primary Vision Grounder: Local Dexter-1 0.8B CUDA (DeskDive `engine/dexter` pattern).
    // Skip Dexter for semantic/diagram visual sub-regions where a 0.8B GUI pointer collapses,
    // AND skip Dexter when this exact query recently missed (`[layar belum berubah]`) so we
    // immediately escalate to Vision Cloud + UIA instead of looping on Dexter.
    let dexter_recently_missed = should_skip_dexter_recent(q);
    if dexter_recently_missed {
        crate::backend::logfile::append(&format!(
            "[grounding] dexter skipped query={:?} reason=recent_miss -> escalating to vision_cloud/uia",
            q
        ));
    }
    if !visual_region && dexter_enabled && !dexter_recently_missed {
        if let Some(ref frame) = frame_opt {
            let screen_rect = (frame.screen_x, frame.screen_y, frame.screen_w, frame.screen_h);
            let url = dexter_url.to_string();
            let key = dexter_api_key.to_string();
            let jpeg = frame.jpeg_bytes.clone();
            let q_owned = q.to_string();
            let dex_res = tokio::task::spawn_blocking(move || {
                dexter::point_target(&url, &key, &jpeg, screen_rect, &q_owned)
            })
            .await;

            match dex_res {
                Ok(Ok(out)) if out.step_status.eq_ignore_ascii_case("impossible") => {
                    crate::backend::logfile::append(&format!(
                        "[grounding] dexter fallback query={:?} reason=step_status_impossible xy=({},{})",
                        q, out.x, out.y
                    ));
                }
                Ok(Ok(out)) => {
                    let in_bounds = out.x >= frame.screen_x
                        && out.y >= frame.screen_y
                        && out.x < frame.screen_x.saturating_add(frame.screen_w)
                        && out.y < frame.screen_y.saturating_add(frame.screen_h);
                    if in_bounds {
                        crate::backend::logfile::append(&format!(
                            "[grounding] tier=3 source=dexter query={:?} xy=({},{}) status={:?} infer_ms={:.0}",
                            q, out.x, out.y, out.step_status, out.inference_ms
                        ));
                        let target = GroundedTarget {
                            x: out.x,
                            y: out.y,
                            rect: (out.x - 14, out.y - 14, 28, 28),
                            elem_id: None,
                            tier: 3,
                            confidence: 0.90,
                            source: "dexter".to_string(),
                        };
                        if let Some(ck) = cache_key_opt {
                            cache_insert(ck, target.clone());
                        }
                        return Some(target);
                    }
                    crate::backend::logfile::append(&format!(
                        "[grounding] dexter fallback query={:?} reason=out_of_bounds xy=({},{})",
                        q, out.x, out.y
                    ));
                }
                Ok(Err(err)) => {
                    crate::backend::logfile::append(&format!(
                        "[grounding] dexter fallback query={:?} reason={}",
                        q, err
                    ));
                }
                Err(err) => {
                    crate::backend::logfile::append(&format!(
                        "[grounding] dexter task error: {}",
                        err
                    ));
                }
            }
        }
    }

    // 3. Secondary Vision Grounder: Scoped ROI Vision Cloud (DeskDive `ScopedQuery` pattern).
    let roi_frame_opt = if visual_region {
        find_best_media_roi(table)
            .and_then(|roi| crate::backend::screen_ring::capture_region_jpeg(roi, 1280))
    } else {
        None
    };
    let vis_frame_opt = roi_frame_opt.as_ref().or(frame_opt.as_ref());
    if let Some(vframe) = vis_frame_opt {
        if let Some((lx, ly)) = vision_ground(
            vframe.jpeg_bytes.clone(),
            vframe.screen_w,
            vframe.screen_h,
            q.to_string(),
        )
        .await
        {
            let vx = (vframe.screen_x + lx).clamp(
                vframe.screen_x,
                vframe.screen_x.saturating_add(vframe.screen_w.saturating_sub(1)),
            );
            let vy = (vframe.screen_y + ly).clamp(
                vframe.screen_y,
                vframe.screen_y.saturating_add(vframe.screen_h.saturating_sub(1)),
            );
            let src = if roi_frame_opt.is_some() {
                "vision_cloud_roi"
            } else {
                "vision_cloud"
            };
            crate::backend::logfile::append(&format!(
                "[grounding] tier=3 source={} query={:?} xy=({},{})",
                src, q, vx, vy
            ));
            let target = GroundedTarget {
                x: vx,
                y: vy,
                rect: (vx - 14, vy - 14, 28, 28),
                elem_id: None,
                tier: 3,
                confidence: if roi_frame_opt.is_some() { 0.88 } else { 0.84 },
                source: src.to_string(),
            };
            if let Some(ck) = cache_key_opt {
                cache_insert(ck, target.clone());
            }
            return Some(target);
        }
    }

    // 4. Last-resort fallback ONLY (when vision layers failed/unavailable):
    // Strict high-confidence UIA match (`>= 0.82`) -> Fast choice model.
    if !visual_region {
        if let Some(hit) = match_uia_fuzzy(q, table) {
            if hit.confidence >= 0.82 {
                crate::backend::logfile::append(&format!(
                    "[grounding] tier=1 source=uia_fallback query={:?} xy=({},{}) conf={:.2}",
                    q, hit.x, hit.y, hit.confidence
                ));
                return Some(hit);
            }
        }

        let cands = top_candidates(table, q, 12);
        if !cands.is_empty() {
            let lines: Vec<String> = cands
                .iter()
                .enumerate()
                .map(|(i, el)| {
                    let label = if el.is_password {
                        "[password]".to_string()
                    } else if !el.name.is_empty() {
                        el.name.clone()
                    } else {
                        el.automation_id.clone()
                    };
                    format!("{}: [{}] \"{}\"", i, el.role, label)
                })
                .collect();
            let prompt = format!(
                "Pilih indeks elemen UI yang paling cocok untuk target: \"{}\"",
                q
            );
            if let Some(idx) = fast_choose(prompt, lines).await {
                if let Some(chosen) = cands.get(idx) {
                    let hit = target_from_elem(chosen, 2, 0.72, "fast_choice");
                    crate::backend::logfile::append(&format!(
                        "[grounding] tier=2 source=fast_choice query={:?} xy=({},{})",
                        q, hit.x, hit.y
                    ));
                    return Some(hit);
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_table() -> ElementTable {
        ElementTable {
            hwnd: 1,
            pid: 99,
            window_title: "Demo".to_string(),
            screen_w: 1920,
            screen_h: 1080,
            hash: 10,
            elements: vec![
                ElementEntry {
                    id: 1,
                    role: "Button".to_string(),
                    name: "Export".to_string(),
                    cx: 100,
                    cy: 100,
                    rect: (80, 88, 40, 24),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 2,
                    role: "Button".to_string(),
                    name: "Save".to_string(),
                    cx: 100,
                    cy: 200,
                    rect: (80, 188, 40, 24),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 3,
                    role: "Button".to_string(),
                    name: "Save".to_string(),
                    cx: 300,
                    cy: 200,
                    rect: (280, 188, 40, 24),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 4,
                    role: "Edit".to_string(),
                    name: "Search".to_string(),
                    automation_id: "search_box".to_string(),
                    cx: 500,
                    cy: 80,
                    rect: (400, 66, 200, 28),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 5,
                    role: "TabItem".to_string(),
                    name: "Settings".to_string(),
                    cx: 700,
                    cy: 50,
                    rect: (660, 38, 80, 24),
                    enabled: true,
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn fuzzy_match_exact_and_role_disambiguation() {
        let tbl = mk_table();
        let hit = match_uia_fuzzy("tombol Export", &tbl).unwrap();
        assert_eq!(hit.elem_id, Some(1));
        assert_eq!(hit.tier, 1);

        let search_hit = match_uia_fuzzy("kolom search", &tbl).unwrap();
        assert_eq!(search_hit.elem_id, Some(4));

        let tab_hit = match_uia_fuzzy("tab Settings", &tbl).unwrap();
        assert_eq!(tab_hit.elem_id, Some(5));
    }

    #[test]
    fn fuzzy_match_ordinals_id_and_en() {
        let tbl = mk_table();
        let first_save = match_uia_fuzzy("first Save button", &tbl).unwrap();
        assert_eq!(first_save.elem_id, Some(2));

        let second_save = match_uia_fuzzy("tombol Save kedua", &tbl).unwrap();
        assert_eq!(second_save.elem_id, Some(3));

        let last_btn = match_uia_fuzzy("tombol terakhir", &tbl).unwrap();
        assert_eq!(last_btn.elem_id, Some(3));

        let first_btn = match_uia_fuzzy("tombol pertama", &tbl).unwrap();
        assert_eq!(first_btn.elem_id, Some(1));
    }

    #[test]
    fn fuzzy_match_returns_none_when_unrelated() {
        let tbl = mk_table();
        assert!(match_uia_fuzzy("quantum carburetor", &tbl).is_none());
        assert!(match_uia_fuzzy("   ", &tbl).is_none());
    }

    #[test]
    fn refuses_giant_image_and_link_containers_for_subregion_queries() {
        let tbl = ElementTable {
            hwnd: 2,
            pid: 100,
            window_title: "Shutterstock - Google Chrome".to_string(),
            screen_w: 1920,
            screen_h: 1200,
            hash: 20,
            elements: vec![
                ElementEntry {
                    id: 10,
                    role: "Image".to_string(),
                    name: "Ilustrasi anatomi mendetail sistem tubuh manusia".to_string(),
                    cx: 960,
                    cy: 600,
                    rect: (500, 220, 920, 760),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 11,
                    role: "Link".to_string(),
                    name: "Gambar Tanpa Batas".to_string(),
                    cx: 1583,
                    cy: 511,
                    rect: (1320, 480, 520, 62),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 12,
                    role: "Button".to_string(),
                    name: "Translate this page".to_string(),
                    cx: 1407,
                    cy: 61,
                    rect: (1390, 45, 34, 32),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 13,
                    role: "Tab".to_string(),
                    name: "Ilustrasi anatomi mendetail".to_string(),
                    cx: 35,
                    cy: 240,
                    rect: (10, 220, 50, 40),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 14,
                    role: "Button".to_string(),
                    name: "Simpan".to_string(),
                    cx: 1080,
                    cy: 1045,
                    rect: (1030, 1025, 100, 40),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 15,
                    role: "Link".to_string(),
                    name: "Ilustrasi anatomi mendetail sistem tubuh manusia".to_string(),
                    cx: 686,
                    cy: 657,
                    rect: (250, 200, 880, 900),
                    enabled: true,
                    ..Default::default()
                },
            ],
        };

        assert!(match_uia_fuzzy("kepala", &tbl).is_none());
        assert!(match_uia_fuzzy("hati", &tbl).is_none());
        assert!(match_uia_fuzzy("paru-paru", &tbl).is_none());
        assert!(match_uia_fuzzy("Ilustrasi gambar anatomi tubuh manusia, kepala di bagian atas tubuh", &tbl).is_none());
        assert!(match_uia_fuzzy("wajah manusia di bagian paling atas gambar preview, di atas bahu", &tbl).is_none());
        assert!(match_uia_fuzzy("peach colored oval head of the illustrated human at top center of the anatomy artwork canvas", &tbl).is_none());
        // Partial title against giant Image/Link containers must be refused.
        let giant_only = ElementTable {
            hwnd: 2,
            pid: 100,
            window_title: "Shutterstock - Google Chrome".to_string(),
            screen_w: 1920,
            screen_h: 1200,
            hash: 21,
            elements: vec![tbl.elements[0].clone(), tbl.elements[5].clone()],
        };
        assert!(match_uia_fuzzy("anatomi mendetail", &giant_only).is_none());
        // Even with a small tab present, never pick giant Image (#10) or giant Link (#15).
        let partial_hit = match_uia_fuzzy("anatomi mendetail", &tbl).unwrap();
        assert_eq!(partial_hit.elem_id, Some(13));
        // Explicit UI control queries still resolve cleanly.
        assert_eq!(match_uia_fuzzy("tombol Simpan", &tbl).unwrap().elem_id, Some(14));
        assert_eq!(match_uia_fuzzy("tab Ilustrasi anatomi", &tbl).unwrap().elem_id, Some(13));
    }

    #[test]
    fn visual_region_query_classification_id_and_en() {
        assert!(is_visual_region_query("hati"));
        assert!(is_visual_region_query("paru-paru"));
        assert!(is_visual_region_query("ginjal"));
        assert!(is_visual_region_query("otak"));
        assert!(is_visual_region_query("kepala manusia di gambar ilustrasi anatomi tubuh"));
        assert!(is_visual_region_query("lungs anatomy drawing"));
        assert!(is_visual_region_query("heart anatomy drawing"));
        assert!(is_visual_region_query("large anatomy poster picture area in the page center"));
        assert!(is_visual_region_query("legend on the bar chart"));

        assert!(!is_visual_region_query("tombol Export"));
        assert!(!is_visual_region_query("kolom search"));
        assert!(!is_visual_region_query("Search field di sidebar ZapFast"));
        assert!(!is_visual_region_query("Search media - Wikimedia Commons"));
        assert!(!is_visual_region_query("tab Settings"));
        assert!(!is_visual_region_query("Save"));
        assert!(!is_visual_region_query("Gambar"));
        assert!(!is_visual_region_query("Back"));
        assert!(!is_visual_region_query("link Ilustrasi anatomi"));
        assert!(!is_visual_region_query(
            "INILAH HOROR NATAL TERBAIK YANG PERNAH KUMAIN.... Fear Not: Christmas Night"
        ));
    }

    #[test]
    fn stop_words_and_short_substrings_do_not_false_match() {
        let tbl = ElementTable {
            hwnd: 3,
            pid: 101,
            window_title: "Chrome".to_string(),
            screen_w: 1920,
            screen_h: 1200,
            hash: 30,
            elements: vec![
                ElementEntry {
                    id: 1,
                    role: "Button".to_string(),
                    name: "Edit".to_string(),
                    cx: 100,
                    cy: 60,
                    rect: (80, 44, 40, 32),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 2,
                    role: "Link".to_string(),
                    name: "Gambar Tanpa Batas".to_string(),
                    cx: 1500,
                    cy: 300,
                    rect: (1400, 280, 200, 40),
                    enabled: true,
                    ..Default::default()
                },
            ],
        };
        assert!(match_uia_fuzzy("di bagian atas", &tbl).is_none());
        assert!(match_uia_fuzzy("the and at of", &tbl).is_none());
        assert!(match_uia_fuzzy("atas", &tbl).is_none());
    }

    #[test]
    fn clamp_bbox_handles_bounds_and_degenerate_rects() {
        assert_eq!(
            clamp_bbox_to_screen((900, 320, 140, 170), (0, 0, 1920, 1200)),
            Some((900, 320, 140, 170))
        );
        assert_eq!(
            clamp_bbox_to_screen((-20, -10, 100, 80), (0, 0, 1920, 1200)),
            Some((0, 0, 80, 70))
        );
        assert_eq!(
            clamp_bbox_to_screen((1880, 1180, 120, 80), (0, 0, 1920, 1200)),
            Some((1880, 1180, 40, 20))
        );
        assert_eq!(
            clamp_bbox_to_screen((100, 100, 2, 2), (0, 0, 1920, 1200)),
            None
        );
        assert_eq!(
            clamp_bbox_to_screen((2000, 100, 100, 100), (0, 0, 1920, 1200)),
            None
        );
    }

    #[test]
    fn find_best_media_roi_and_map_back_to_screen() {
        let tbl = ElementTable {
            hwnd: 1,
            pid: 10,
            window_title: "Chrome".to_string(),
            screen_w: 1920,
            screen_h: 1200,
            hash: 1,
            elements: vec![
                ElementEntry {
                    id: 1,
                    role: "Image".to_string(),
                    name: "tiny icon".to_string(),
                    cx: 40,
                    cy: 40,
                    rect: (20, 20, 40, 40),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 2,
                    role: "Image".to_string(),
                    name: "Ilustrasi anatomi".to_string(),
                    cx: 960,
                    cy: 640,
                    rect: (720, 260, 480, 760),
                    enabled: true,
                    ..Default::default()
                },
            ],
        };
        let roi = find_best_media_roi(&tbl).expect("should select anatomy image ROI");
        assert_eq!(roi, (704, 244, 512, 792));
        let abs = map_roi_bbox_to_screen((100, 200, 80, 90), roi).unwrap();
        assert_eq!(abs, (804, 444, 80, 90));
    }

    #[tokio::test]
    async fn resolve_target_is_vision_first_with_strict_uia_fallback() {
        let tbl = mk_table();
        let ring = ScreenRingService::new();
        // 1. Vision Cloud must be preferred BEFORE UIA fuzzy even when UIA contains "Export".
        let hit_vis = resolve_target(
            "tombol Export",
            &tbl,
            &ring,
            false,
            "ws://127.0.0.1:8765/ws",
            "",
            |_q, _c| async { Some(0) },
            |_jpg, _w, _h, _desc| async { Some((432, 321)) },
        )
        .await;
        if let Some(h) = hit_vis {
            assert_eq!(h.source, "vision_cloud");
            assert_eq!((h.x, h.y), (432, 321));

            // 2. Repeated query on same fresh frame hits GroundingCache without re-calling Vision.
            let hit_cached = resolve_target(
                "tombol Export",
                &tbl,
                &ring,
                false,
                "ws://127.0.0.1:8765/ws",
                "",
                |_q, _c| async { None },
                |_jpg, _w, _h, _desc| async { None },
            )
            .await
            .expect("cached hit should return");
            assert_eq!(hit_cached.source, "vision_cloud");
            assert_eq!((hit_cached.x, hit_cached.y), (432, 321));
        }

        // 3. For an uncached query when Vision returns None, strict UIA (>= 0.82) rescues exact matches.
        let hit_fb = resolve_target(
            "tab Settings",
            &tbl,
            &ring,
            false,
            "ws://127.0.0.1:8765/ws",
            "",
            |_q, _c| async { None },
            |_jpg, _w, _h, _desc| async { None },
        )
        .await;
        assert_eq!(hit_fb.as_ref().and_then(|h| h.elem_id), Some(5));
        assert_eq!(hit_fb.as_ref().map(|h| h.source.as_str()), Some("uia_fuzzy"));
    }

    fn button(id: u32, name: &str, x: i32, y: i32) -> ElementEntry {
        ElementEntry {
            id,
            role: "Button".to_string(),
            name: name.to_string(),
            cx: x,
            cy: y,
            rect: (x - 40, y - 14, 80, 28),
            enabled: true,
            ..Default::default()
        }
    }

    fn toolbar() -> ElementTable {
        ElementTable {
            hwnd: 1,
            screen_w: 1920,
            screen_h: 1200,
            elements: vec![
                button(1, "Save (Ctrl+S)", 100, 40),
                button(2, "OpenAI 1", 300, 400),
                button(3, "OpenAI 2", 300, 440),
                button(4, "Hapus", 700, 400),
                button(5, "Hapus", 700, 440),
                ElementEntry { role: "MenuItem".to_string(), ..button(6, "Edit", 60, 10) },
            ],
            ..Default::default()
        }
    }

    fn dexter_at(x: i32, y: i32) -> GroundedTarget {
        GroundedTarget {
            x,
            y,
            rect: (x - 14, y - 14, 28, 28),
            elem_id: None,
            tier: 3,
            confidence: 0.9,
            source: "dexter".to_string(),
        }
    }

    #[test]
    fn an_exact_label_beats_the_visual_guess() {
        let t = toolbar();
        let one = |q: &str| exact_label_matches(q, &t).iter().map(|h| (h.x, h.y)).collect::<Vec<_>>();
        assert_eq!(one("OpenAI 2"), [(300, 440)]);
        assert_eq!(one("tombol Save"), [(100, 40)]);
        assert_eq!(one("Edit"), [(60, 10)]);
        assert_eq!(one("Hapus").len(), 2);
        assert!(one("ikon gerigi").is_empty());
        // Points taken from the real log, where "OpenAI 2" was clicked all over the screen.
        for p in [(1139, 267), (440, 676), (741, 962), (289, 419)] {
            let h = reconcile_with_uia("OpenAI 2", dexter_at(p.0, p.1), &t);
            assert_eq!((h.x, h.y), (300, 440));
        }
    }

    #[test]
    fn the_visual_guess_picks_between_equal_labels_and_stays_when_uia_knows_nothing() {
        let t = toolbar();
        let h = reconcile_with_uia("Hapus", dexter_at(690, 455), &t);
        assert_eq!((h.x, h.y), (700, 440));
        let icon = reconcile_with_uia("ikon gerigi", dexter_at(1800, 40), &t);
        assert_eq!((icon.x, icon.y), (1800, 40));
    }

    #[test]
    fn a_label_without_a_shared_word_is_suspicious() {
        assert!(label_contradicts("OpenAI 2", "Gmail"));
        assert!(!label_contradicts("tombol Export", "Export video"));
        assert!(!label_contradicts("tombol", "Gmail"));
        assert!(!label_contradicts("OpenAI 2", ""));
    }

    #[test]
    fn uia_edit_target_picks_chat_composer_and_miss_ring_skips_dexter() {
        let tbl = ElementTable {
            hwnd: 9,
            pid: 500,
            window_title: "ZapFast".to_string(),
            screen_w: 1920,
            screen_h: 1200,
            hash: 99,
            elements: vec![
                ElementEntry {
                    id: 10,
                    role: "Edit".to_string(),
                    name: "Search or start a new chat".to_string(),
                    cx: 220,
                    cy: 110,
                    rect: (40, 92, 360, 36),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 25,
                    role: "Edit".to_string(),
                    name: "Type a message".to_string(),
                    cx: 1180,
                    cy: 1150,
                    rect: (620, 1130, 1120, 40),
                    enabled: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 26,
                    role: "Button".to_string(),
                    name: "Voice message".to_string(),
                    cx: 1873,
                    cy: 1150,
                    rect: (1850, 1130, 46, 40),
                    enabled: true,
                    ..Default::default()
                },
            ],
        };
        let hit = match_uia_edit_target("Type a message", &tbl).expect("must find chat Edit box");
        assert_eq!(hit.elem_id, Some(25));
        assert_eq!((hit.x, hit.y), (1180, 1150));

        let hit_generic = match_uia_edit_target("kotak pesan", &tbl).expect("must find bottom composer");
        assert_eq!(hit_generic.elem_id, Some(25));

        let unique_q = "unique_dexter_miss_probe_xyz";
        assert!(!should_skip_dexter_recent(unique_q));
        record_dexter_miss(unique_q);
        assert!(should_skip_dexter_recent(unique_q));
    }
}

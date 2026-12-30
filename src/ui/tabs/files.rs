use crate::backend::clipboard;
use crate::backend::phone_share::{self, PhoneShareController};
use crate::backend::store::StoreManager;
use crate::backend::system;
use crate::events::{PhoneShareSnapshot, UiSender};
use crate::state::{now_unix_ms, tr, ClipboardEntry, FileCardInfo, FileHit};
use crate::ui::d2d::{rasterize_svg_premul_bgra, Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::{file_badge_style, IconId};
use crate::ui::widgets::{
    draw_icon_btn, draw_pill_btn, CursorKind, HitRegistry, ScrollState, TextInputState,
    TextInputStyle, UiInput,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use std::collections::HashMap;
use std::sync::Arc;

fn smooth_var(cur: &mut f32, target: f32, speed: f32, dt: f32) {
    let k = (1.0 - (-speed * dt.max(0.001)).exp()).clamp(0.06, 1.0);
    *cur += (target - *cur) * k;
    if (*cur - target).abs() < 0.002 {
        *cur = target;
    }
}

fn hover_factor(map: &mut HashMap<String, f32>, key: &str, hovered: bool, dt: f32) -> f32 {
    if map.len() >= 128 && !map.contains_key(key) {
        map.clear();
    }
    let target = if hovered { 1.0 } else { 0.0 };
    let v = map.entry(key.to_string()).or_insert(target);
    smooth_var(v, target, 18.0, dt);
    *v
}

fn copy_clip_entry(entry: &ClipboardEntry) {
    if !entry.image.is_empty() {
        if let Some((_, b64)) = entry.image.split_once(";base64,") {
            if let Ok(bytes) = B64.decode(b64.trim()) {
                let _ = clipboard::copy_image_bytes_silent(&bytes);
                return;
            }
        }
        let _ = clipboard::copy_image_bytes_silent(entry.image.as_bytes());
    } else if entry.kind == clipboard::KIND_SECRET {
        let _ = clipboard::copy_secret_silent(&entry.text);
    } else {
        let _ = clipboard::copy_text_silent(&entry.text);
    }
}

fn is_link_clip(c: &ClipboardEntry) -> bool {
    if !c.image.is_empty() {
        return false;
    }
    if c.kind == "url" || c.kind == "link" {
        return true;
    }
    let t = c.text.trim();
    t.starts_with("http://") || t.starts_with("https://")
}

fn is_file_clip(c: &ClipboardEntry) -> bool {
    if !c.image.is_empty() || is_link_clip(c) {
        return false;
    }
    if c.kind == "file" || c.kind == "files" {
        return true;
    }
    let t = c.text.trim();
    let b = t.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || t.starts_with("\\\\")
}

fn extract_link_host_and_path(url: &str) -> (String, String) {
    let trimmed = url.trim();
    let no_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let clean = no_scheme.trim_end_matches('/');
    let host_part = clean
        .split(&['/', '?', '#'][..])
        .next()
        .unwrap_or(clean);
    let host = host_part.strip_prefix("www.").unwrap_or(host_part);
    (host.to_string(), clean.to_string())
}

fn format_relative_age(at_ms: i64, is_id: bool) -> String {
    if at_ms <= 0 {
        return if is_id { "baru" } else { "now" }.to_string();
    }
    let now = now_unix_ms();
    let diff = now.saturating_sub(at_ms).max(0);
    if diff < 45_000 {
        if is_id { "baru" } else { "now" }.to_string()
    } else if diff < 3_600_000 {
        format!("{}m", (diff / 60_000).max(1))
    } else if diff < 86_400_000 {
        format!("{}h", (diff / 3_600_000).max(1))
    } else {
        format!("{}d", (diff / 86_400_000).max(1))
    }
}

fn build_file_icon_svg(badge: &str, hex: &str, is_dir: bool, ext: &str) -> String {
    if is_dir {
        return r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
<path d="M5 12 C5 9.8 6.8 8 9 8 L19.5 8 L23.5 12.5 L39 12.5 C41.2 12.5 43 14.3 43 16.5 L43 37 C43 39.2 41.2 41 39 41 L9 41 C6.8 41 5 39.2 5 37 Z" fill="#0284c7"/>
<rect x="5" y="15" width="38" height="26" rx="4.5" fill="#38bdf8"/>
<path d="M6 17.5 C6 16.1 7.1 15 8.5 15 L39.5 15 C40.9 15 42 16.1 42 17.5 L42 20 L6 20 Z" fill="#7dd3fc" opacity="0.65"/>
</svg>"##.to_string();
    }

    let ext_low = ext.to_ascii_lowercase();
    if matches!(ext_low.as_str(), "md" | "txt" | "rtf" | "log") || badge == "DOC" || badge == "FILE" {
        let (accent_top, accent_bot) = if ext_low == "md" {
            ("#93c5fd", "#86efac")
        } else if badge == "DOC" {
            ("#60a5fa", "#818cf8")
        } else {
            ("#cbd5e1", "#94a3b8")
        };
        return format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
<defs>
<linearGradient id="gdoc" x1="0" y1="0" x2="1" y2="1">
<stop offset="0%" stop-color="{accent_top}"/>
<stop offset="100%" stop-color="{accent_bot}"/>
</linearGradient>
</defs>
<path d="M11 4 L29.5 4 L39 13.5 L39 41.5 C39 43.4 37.4 45 35.5 45 L11 45 C9.1 45 7.5 43.4 7.5 41.5 L7.5 7.5 C7.5 5.6 9.1 4 11 4 Z" fill="#ffffff"/>
<path d="M29.5 4 L39 13.5 L31.8 13.5 C30.5 13.5 29.5 12.5 29.5 11.2 Z" fill="#dbe4f0"/>
<rect x="13" y="16" width="20" height="20" rx="3" fill="url(#gdoc)" opacity="0.82"/>
</svg>"##
        );
    }

    match badge {
        "PDF" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
<path d="M11 4 L29.5 4 L39 13.5 L39 41.5 C39 43.4 37.4 45 35.5 45 L11 45 C9.1 45 7.5 43.4 7.5 41.5 L7.5 7.5 C7.5 5.6 9.1 4 11 4 Z" fill="#ffffff"/>
<path d="M29.5 4 L39 13.5 L31.8 13.5 C30.5 13.5 29.5 12.5 29.5 11.2 Z" fill="#fecaca"/>
<path d="M17.5 23 C19.8 17.8 22.2 12.5 22.8 12.5 C23.6 12.5 24 18.8 27.5 22 C30 24.3 31.8 22.8 29.8 21.4 C26.5 19.2 18.5 21.4 15.8 24 C14.5 25.3 16.1 26.3 17.5 23 Z" fill="none" stroke="#ef4444" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
<rect x="10.5" y="29.5" width="25" height="11" rx="3" fill="#ef4444"/>
</svg>"##.to_string(),
        "XLS" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
<path d="M11 4 L29.5 4 L39 13.5 L39 41.5 C39 43.4 37.4 45 35.5 45 L11 45 C9.1 45 7.5 43.4 7.5 41.5 L7.5 7.5 C7.5 5.6 9.1 4 11 4 Z" fill="#ffffff"/>
<path d="M29.5 4 L39 13.5 L31.8 13.5 C30.5 13.5 29.5 12.5 29.5 11.2 Z" fill="#bbf7d0"/>
<rect x="13" y="13" width="9" height="4.5" rx="1" fill="#10b981" opacity="0.88"/>
<rect x="24" y="13" width="9" height="4.5" rx="1" fill="#34d399" opacity="0.65"/>
<rect x="13" y="19.5" width="9" height="4.5" rx="1" fill="#34d399" opacity="0.65"/>
<rect x="24" y="19.5" width="9" height="4.5" rx="1" fill="#10b981" opacity="0.88"/>
<rect x="10.5" y="29.5" width="25" height="11" rx="3" fill="#059669"/>
</svg>"##.to_string(),
        "PPT" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
<path d="M11 4 L29.5 4 L39 13.5 L39 41.5 C39 43.4 37.4 45 35.5 45 L11 45 C9.1 45 7.5 43.4 7.5 41.5 L7.5 7.5 C7.5 5.6 9.1 4 11 4 Z" fill="#ffffff"/>
<path d="M29.5 4 L39 13.5 L31.8 13.5 C30.5 13.5 29.5 12.5 29.5 11.2 Z" fill="#fed7aa"/>
<circle cx="19" cy="19" r="5" fill="#f97316" opacity="0.88"/>
<rect x="26" y="15" width="7" height="2.4" rx="1.2" fill="#94a3b8"/>
<rect x="26" y="19.5" width="5.5" height="2.4" rx="1.2" fill="#cbd5e1"/>
<rect x="10.5" y="29.5" width="25" height="11" rx="3" fill="#ea580c"/>
</svg>"##.to_string(),
        "ZIP" => r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
<path d="M11 4 L29.5 4 L39 13.5 L39 41.5 C39 43.4 37.4 45 35.5 45 L11 45 C9.1 45 7.5 43.4 7.5 41.5 L7.5 7.5 C7.5 5.6 9.1 4 11 4 Z" fill="#fef3c7"/>
<path d="M29.5 4 L39 13.5 L31.8 13.5 C30.5 13.5 29.5 12.5 29.5 11.2 Z" fill="#fbbf24"/>
<rect x="20" y="7" width="4" height="3" rx="0.8" fill="#b45309"/>
<rect x="22" y="11" width="4" height="3" rx="0.8" fill="#b45309"/>
<rect x="20" y="15" width="4" height="3" rx="0.8" fill="#b45309"/>
<rect x="22" y="19" width="4" height="3" rx="0.8" fill="#b45309"/>
<rect x="10.5" y="29.5" width="25" height="11" rx="3" fill="#d97706"/>
</svg>"##.to_string(),
        "CODE" => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
<path d="M11 4 L29.5 4 L39 13.5 L39 41.5 C39 43.4 37.4 45 35.5 45 L11 45 C9.1 45 7.5 43.4 7.5 41.5 L7.5 7.5 C7.5 5.6 9.1 4 11 4 Z" fill="#f8fafc"/>
<path d="M29.5 4 L39 13.5 L31.8 13.5 C30.5 13.5 29.5 12.5 29.5 11.2 Z" fill="#e2e8f0"/>
<path d="M18.5 15.5 L14 20 L18.5 24.5" fill="none" stroke="{hex}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M27.5 15.5 L32 20 L27.5 24.5" fill="none" stroke="{hex}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>
<rect x="10.5" y="29.5" width="25" height="11" rx="3" fill="{hex}"/>
</svg>"##
        ),
        _ => format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">
<path d="M11 4 L29.5 4 L39 13.5 L39 41.5 C39 43.4 37.4 45 35.5 45 L11 45 C9.1 45 7.5 43.4 7.5 41.5 L7.5 7.5 C7.5 5.6 9.1 4 11 4 Z" fill="#ffffff"/>
<path d="M29.5 4 L39 13.5 L31.8 13.5 C30.5 13.5 29.5 12.5 29.5 11.2 Z" fill="#e2e8f0"/>
<rect x="13" y="14" width="13" height="2.4" rx="1.2" fill="{hex}" opacity="0.82"/>
<rect x="13" y="19" width="18" height="2.2" rx="1.1" fill="#94a3b8"/>
<rect x="13" y="23.5" width="14" height="2.2" rx="1.1" fill="#94a3b8"/>
<rect x="10.5" y="29.5" width="25" height="11" rx="3" fill="{hex}"/>
</svg>"##
        ),
    }
}

fn draw_file_type_logo(
    d2d: &mut D2dEngine,
    cache: &mut HashMap<String, Vec<u8>>,
    ico_r: Rect,
    ext: &str,
    is_dir: bool,
) {
    let (badge, hex) = file_badge_style(ext, is_dir);
    let ext_low = ext.to_ascii_lowercase();
    let is_clean_doc = !is_dir
        && (matches!(ext_low.as_str(), "md" | "txt" | "rtf" | "log")
            || badge == "DOC"
            || badge == "FILE");
    let key = if is_dir {
        "DIR".to_string()
    } else if ext_low == "md" {
        "MD".to_string()
    } else if is_clean_doc && badge == "DOC" {
        "CLEAN_DOC".to_string()
    } else if is_clean_doc {
        "CLEAN_FILE".to_string()
    } else {
        badge.to_string()
    };
    if !cache.contains_key(&key) {
        if cache.len() >= 36 {
            cache.clear();
        }
        let svg = build_file_icon_svg(badge, hex, is_dir, ext);
        if let Some(bgra) = rasterize_svg_premul_bgra(&svg, 96, 96) {
            cache.insert(key.clone(), bgra);
        }
    }
    if let Some(bgra) = cache.get(&key) {
        let slot = format!("file_ico:{}", key);
        d2d.update_dynamic_bgra(&slot, 96, 96, 1, bgra);
        d2d.draw_dynamic_slot(&slot, ico_r, 1.0);
    }
    if !is_dir && !is_clean_doc {
        let rib_y = ico_r.y + ico_r.h * (29.5 / 48.0);
        let rib_h = ico_r.h * (11.0 / 48.0);
        let rib_r = Rect::new(
            ico_r.x + ico_r.w * (10.5 / 48.0),
            rib_y,
            ico_r.w * (25.0 / 48.0),
            rib_h,
        );
        d2d.draw_text(
            badge,
            rib_r,
            &TextStyle::default()
                .size(if badge.len() >= 4 { 6.8 } else { 7.8 })
                .bold()
                .color(Color::white(0.98))
                .center()
                .vcenter(),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesSubTab {
    Clipboard,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipTypeFilter {
    All,
    Text,
    Link,
    Image,
    File,
}

pub struct FilesTabState {
    pub sub: FilesSubTab,
    pub phone_open: bool,
    pub filter: ClipTypeFilter,
    pub search_open: bool,
    pub search_anim: f32,
    pub seg_anim: f32,
    pub filter_anim_x: f32,
    pub filter_anim_alpha: f32,
    pub view_anim: f32,
    pub view_dir: f32,
    pub phone_anim: f32,
    pub item_hover: HashMap<String, f32>,
    pub search_input: TextInputState,
    pub last_search_q: String,
    pub search_dirty_since_ms: u64,
    pub scroll: ScrollState,
    pub file_info_cache: HashMap<String, Option<FileCardInfo>>,
    pub icon_rasters: HashMap<String, Vec<u8>>,
    pub copy_flash_idx: Option<usize>,
    pub copy_flash_until_ms: u64,
    pub phone_link_copied_until_ms: u64,
    pub phone_arrived_path: Option<String>,
    pub phone_arrived_name: String,
    pub phone_arrived_at_ms: u64,
    pub phone_arrived_until_ms: u64,
    pub drag_candidate: Option<(String, f32, f32)>,
    pub suppress_click_path: Option<String>,
    pub pending_drag_out: Option<String>,
}

impl Default for FilesTabState {
    fn default() -> Self {
        Self {
            sub: FilesSubTab::Clipboard,
            phone_open: false,
            filter: ClipTypeFilter::All,
            search_open: false,
            search_anim: 0.0,
            seg_anim: 0.0,
            filter_anim_x: 0.0,
            filter_anim_alpha: 0.0,
            view_anim: 1.0,
            view_dir: 1.0,
            phone_anim: 0.0,
            item_hover: HashMap::new(),
            search_input: TextInputState::default(),
            last_search_q: String::new(),
            search_dirty_since_ms: 0,
            scroll: ScrollState::default(),
            file_info_cache: HashMap::new(),
            icon_rasters: HashMap::new(),
            copy_flash_idx: None,
            copy_flash_until_ms: 0,
            phone_link_copied_until_ms: 0,
            phone_arrived_path: None,
            phone_arrived_name: String::new(),
            phone_arrived_at_ms: 0,
            phone_arrived_until_ms: 0,
            drag_candidate: None,
            suppress_click_path: None,
            pending_drag_out: None,
        }
    }
}

impl FilesTabState {
    pub fn is_animating(&self) -> bool {
        let seg_target = if self.sub == FilesSubTab::Files { 1.0 } else { 0.0 };
        let phone_target = if self.sub == FilesSubTab::Files && self.phone_open {
            1.0
        } else {
            0.0
        };
        (self.seg_anim - seg_target).abs() > 0.004
            || (self.phone_anim - phone_target).abs() > 0.004
            || self.view_anim < 0.995
            || (self.search_anim > 0.005 && self.search_anim < 0.995)
            || self.item_hover.values().any(|&v| v > 0.01 && v < 0.99)
    }

    pub fn has_active_arrival(&self, now_ms: u64) -> bool {
        now_ms < self.phone_arrived_until_ms
    }
}

fn file_pin_key(path: &str) -> String {
    format!("file:{}", path.to_lowercase())
}

fn clip_pin_key(c: &ClipboardEntry) -> String {
    if !c.image.is_empty() {
        format!("img:{}", c.at)
    } else {
        let head: String = c.text.chars().take(64).collect();
        format!("{}:{}", c.kind, head)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_files(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    clips: &[ClipboardEntry],
    pins: &[String],
    shelf: &[String],
    search_hits: &[FileHit],
    files_drag_over: bool,
    is_id: bool,
    accent: Color,
    phone_share: &PhoneShareSnapshot,
    phone_ctrl: &Arc<PhoneShareController>,
    state: &mut FilesTabState,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    let hdr = Rect::new(notch_rect.x + 14.0, notch_rect.y + 38.0, notch_rect.w - 28.0, 26.0);

    // 1. Segmented Control: Clipboard | Files (liquid sliding highlight pill with directional stretch)
    let seg_r = Rect::new(hdr.x, hdr.y, 136.0, 26.0);
    d2d.fill_rounded_rect(seg_r, 13.0, Color::white(0.06));
    d2d.stroke_rounded_rect(seg_r, 13.0, 1.0, Color::white(0.09));

    let seg_target = if state.sub == FilesSubTab::Files { 1.0 } else { 0.0 };
    let (seg_pos, seg_stretch) = hits.step_segmented("files_sub_tab", seg_target, input.dt);
    state.seg_anim = seg_pos;

    let clip_btn = Rect::new(seg_r.x + 3.0, seg_r.y + 3.0, 72.0, 20.0);
    let files_btn = Rect::new(seg_r.x + 76.0, seg_r.y + 3.0, 57.0, 20.0);
    let base_x = clip_btn.x + (files_btn.x - clip_btn.x) * seg_pos.clamp(0.0, 1.0);
    let base_w = clip_btn.w + (files_btn.w - clip_btn.w) * seg_pos.clamp(0.0, 1.0);
    let extra_w = (seg_stretch.abs() * 14.0).min(12.0);
    let pill_w = (base_w + extra_w).min(seg_r.w - 6.0);
    let pill_h = (20.0 - seg_stretch.abs() * 2.2).max(17.5);
    let min_px = seg_r.x + 3.0;
    let max_px = (seg_r.right() - 3.0 - pill_w).max(min_px);
    let pill_x = (base_x + base_w * 0.5 + seg_stretch * 6.0 - pill_w * 0.5).clamp(min_px, max_px);
    let active_pill = Rect::new(pill_x, seg_r.y + (seg_r.h - pill_h) * 0.5, pill_w, pill_h);
    d2d.fill_rounded_rect(active_pill, pill_h * 0.5, Color::white(0.16));
    d2d.stroke_rounded_rect(active_pill, pill_h * 0.5, 1.0, Color::white(0.16));

    let segs: [(FilesSubTab, &str, &str, Rect); 2] = [
        (FilesSubTab::Clipboard, "files_tab_clip", "Clipboard", clip_btn),
        (FilesSubTab::Files, "files_tab_files", "Files", files_btn),
    ];
    for (idx, (tab_kind, hit_id, label, br)) in segs.into_iter().enumerate() {
        let active = state.sub == tab_kind;
        let h = hits.register(hit_id.to_string(), br, CursorKind::Pointer, None, input);
        if !active && h.hovered {
            d2d.fill_rounded_rect(br, 10.0, Color::white(0.06));
        }
        let act_w = (1.0 - (seg_pos - idx as f32).abs()).clamp(0.0, 1.0);
        let idle_fg = Color::white(if h.hovered { 0.85 } else { 0.56 });
        let fg = idle_fg.lerp(Color::white(0.96), act_w);
        d2d.draw_text(
            label,
            br,
            &TextStyle::default()
                .size(10.5)
                .semibold()
                .color(fg)
                .center()
                .vcenter(),
        );
        if h.clicked && (state.sub != tab_kind || state.phone_open) {
            state.view_dir = if tab_kind == FilesSubTab::Files { 1.0 } else { -1.0 };
            state.view_anim = 0.0;
            state.sub = tab_kind;
            state.phone_open = false;
            if tab_kind == FilesSubTab::Files {
                state.search_open = false;
            }
            state.scroll.offset = 0.0;
            state.scroll.target = 0.0;
            hits.focused_input = None;
        }
    }

    // 2. Right header controls per active mode
    if state.sub == FilesSubTab::Clipboard {
        // Grouped 4-icon type filter pill (Text | Link | Image | File)
        let filt_r = Rect::new(seg_r.right() + 8.0, hdr.y, 114.0, 26.0);
        d2d.fill_rounded_rect(filt_r, 13.0, Color::white(0.055));
        d2d.stroke_rounded_rect(filt_r, 13.0, 1.0, Color::white(0.08));

        let filters = [
            (ClipTypeFilter::Text, "txt", IconId::AlignLeft, tr(is_id, "Text", "Teks")),
            (ClipTypeFilter::Link, "lnk", IconId::Link, "Link"),
            (ClipTypeFilter::Image, "img", IconId::Image, tr(is_id, "Image", "Gambar")),
            (ClipTypeFilter::File, "file", IconId::FileText, "File"),
        ];

        let mut target_rel = 0.0f32;
        let mut has_active_filter = false;
        for (idx, (f, _, _, _)) in filters.iter().enumerate() {
            if state.filter == *f {
                target_rel = idx as f32 * 27.0;
                has_active_filter = true;
                break;
            }
        }
        if has_active_filter && state.filter_anim_alpha <= 0.01 {
            state.filter_anim_x = target_rel;
        } else if has_active_filter {
            smooth_var(&mut state.filter_anim_x, target_rel, 20.0, input.dt);
        }
        smooth_var(
            &mut state.filter_anim_alpha,
            if has_active_filter { 1.0 } else { 0.0 },
            18.0,
            input.dt,
        );
        if state.filter_anim_alpha > 0.02 {
            d2d.fill_rounded_rect(
                Rect::new(filt_r.x + 3.0 + state.filter_anim_x, filt_r.y + 3.0, 25.0, 20.0),
                10.0,
                Color::white(0.16 * state.filter_anim_alpha),
            );
        }

        let mut ix = filt_r.x + 3.0;
        for (f, k, icon, tip) in filters {
            let active = state.filter == f;
            let btn = Rect::new(ix, filt_r.y + 3.0, 25.0, 20.0);
            if draw_icon_btn(
                d2d,
                hits,
                &format!("clip_f_{}", k),
                btn,
                icon,
                12.0,
                if active { Color::white(0.96) } else { Color::white(0.55) },
                Color::white(0.08),
                Some(tip),
                input,
            ) {
                state.filter = if active { ClipTypeFilter::All } else { f };
                state.scroll.target = 0.0;
            }
            ix += 27.0;
        }

        // Far-right circular Trash & Search buttons (matching Photo 1, pure circular hover)
        let trash_r = Rect::new(hdr.right() - 26.0, hdr.y, 26.0, 26.0);
        let trash_hit = hits.register(
            "clip_clear",
            trash_r,
            CursorKind::Pointer,
            Some(tr(is_id, "Clear unpinned clipboard", "Bersihkan clipboard (kecuali pin)").to_string()),
            input,
        );
        d2d.fill_circle(
            trash_r.center_x(),
            trash_r.center_y(),
            13.0,
            if trash_hit.hovered {
                Color::rgba(239, 68, 68, 0.24)
            } else {
                Color::white(0.075)
            },
        );
        d2d.stroke_circle(
            trash_r.center_x(),
            trash_r.center_y(),
            13.0,
            1.0,
            if trash_hit.hovered {
                Color::rgba(239, 68, 68, 0.42)
            } else {
                Color::white(0.09)
            },
        );
        d2d.draw_icon(
            IconId::Trash,
            Rect::new(trash_r.center_x() - 6.25, trash_r.center_y() - 6.25, 12.5, 12.5),
            if trash_hit.hovered { Color::rgb(252, 165, 165) } else { Color::white(0.68) },
            1.85,
            1.0,
        );
        if trash_hit.clicked {
            let kept: Vec<ClipboardEntry> = clips
                .iter()
                .filter(|c| pins.iter().any(|p| p == &clip_pin_key(c)))
                .cloned()
                .collect();
            if let Ok(v) = serde_json::to_value(kept) {
                store.set(Some(ui), "clipboardHistory", v);
            }
        }

        let sx = trash_r.x - 7.0;
        let target_anim = if state.search_open { 1.0 } else { 0.0 };
        smooth_var(&mut state.search_anim, target_anim, 16.0, input.dt);

        if state.search_anim > 0.04 || state.search_open {
            let cur_w = 26.0 + (176.0 - 26.0) * state.search_anim;
            let cap_r = Rect::new(sx - cur_w, hdr.y, cur_w, 26.0);
            let focused_search = hits.focused_input.as_deref() == Some("input:files_search_inp");
            d2d.fill_rounded_rect(
                cap_r,
                13.0,
                Color::white(if focused_search { 0.10 } else { 0.075 }),
            );
            d2d.stroke_rounded_rect(
                cap_r,
                13.0,
                1.0,
                Color::white(if focused_search { 0.26 } else { 0.11 }),
            );
            d2d.push_clip_rect(cap_r);
            d2d.draw_icon(
                IconId::Search,
                Rect::new(cap_r.x + 8.0, cap_r.center_y() - 6.0, 12.0, 12.0),
                if focused_search { accent } else { Color::white(0.62) },
                1.85,
                1.0,
            );
            if cur_w > 64.0 {
                let mut cap = TextInputStyle::capsule(26.0);
                cap.bg = Color::rgba(0, 0, 0, 0.0);
                cap.hover_bg = Color::rgba(0, 0, 0, 0.0);
                cap.focus_bg = Color::rgba(0, 0, 0, 0.0);
                cap.border = Color::rgba(0, 0, 0, 0.0);
                cap.focus_border = Color::rgba(0, 0, 0, 0.0);
                cap.pad_left = 26.0;
                cap.pad_right = 24.0;
                let act = state.search_input.draw_styled(
                    d2d,
                    hits,
                    "files_search_inp",
                    cap_r,
                    tr(is_id, "Search...", "Cari..."),
                    false,
                    Some(
                        TextStyle::default()
                            .size(11.0)
                            .color(Color::white(0.92))
                            .vcenter()
                            .nowrap(),
                    ),
                    &cap,
                    input,
                );
                if act.changed {
                    state.search_dirty_since_ms = input.now_ms;
                    state.scroll.target = 0.0;
                    if state.search_input.text.trim().is_empty() {
                        state.last_search_q.clear();
                    }
                }
                if act.escaped {
                    state.search_open = false;
                    hits.focused_input = None;
                }
                if draw_icon_btn(
                    d2d,
                    hits,
                    "files_search_close",
                    Rect::new(cap_r.right() - 22.0, cap_r.y + 3.5, 19.0, 19.0),
                    IconId::Close,
                    10.5,
                    Color::white(0.58),
                    Color::white(0.10),
                    Some("Close"),
                    input,
                ) {
                    state.search_input.text.clear();
                    state.search_input.cursor = 0;
                    state.search_input.sel_anchor = None;
                    state.search_input.scroll_x = 0.0;
                    state.last_search_q.clear();
                    state.search_open = false;
                    state.scroll.target = 0.0;
                    hits.focused_input = None;
                }
            }
            d2d.pop_clip_rect();
        } else {
            let srch_r = Rect::new(sx - 26.0, hdr.y, 26.0, 26.0);
            let srch_hit = hits.register(
                "files_search_btn",
                srch_r,
                CursorKind::Pointer,
                Some(tr(is_id, "Search clipboard", "Cari clipboard").to_string()),
                input,
            );
            d2d.fill_circle(
                srch_r.center_x(),
                srch_r.center_y(),
                13.0,
                Color::white(if srch_hit.hovered { 0.14 } else { 0.075 }),
            );
            d2d.stroke_circle(
                srch_r.center_x(),
                srch_r.center_y(),
                13.0,
                1.0,
                Color::white(if srch_hit.hovered { 0.18 } else { 0.09 }),
            );
            d2d.draw_icon(
                IconId::Search,
                Rect::new(srch_r.center_x() - 6.25, srch_r.center_y() - 6.25, 12.5, 12.5),
                Color::white(if srch_hit.hovered { 0.94 } else { 0.68 }),
                1.85,
                1.0,
            );
            if srch_hit.clicked {
                state.search_open = true;
                hits.focused_input = Some("input:files_search_inp".to_string());
            }
        }
    } else {
        // Files mode: far-right [📱 Phone] pill button + helper text (matching Photo 2!)
        let phone_w = 78.0;
        let phone_r = Rect::new(hdr.right() - phone_w, hdr.y, phone_w, 26.0);
        let ph_hit = hits.register(
            "files_phone_btn",
            phone_r,
            CursorKind::Pointer,
            Some(
                tr(
                    is_id,
                    "Transfer files between Phone and Laptop over Wi-Fi",
                    "Kirim / terima file antara HP dan Laptop lewat Wi-Fi",
                )
                .to_string(),
            ),
            input,
        );
        let ph_bg = if state.phone_open {
            accent.with_alpha(if ph_hit.hovered { 0.30 } else { 0.22 })
        } else if ph_hit.hovered {
            Color::white(0.14)
        } else {
            Color::white(0.08)
        };
        let ph_bd = if state.phone_open {
            accent.with_alpha(0.65)
        } else {
            Color::white(if ph_hit.hovered { 0.20 } else { 0.11 })
        };
        d2d.fill_rounded_rect(phone_r, 13.0, ph_bg);
        d2d.stroke_rounded_rect(phone_r, 13.0, 1.0, ph_bd);
        let ph_fg = if state.phone_open || ph_hit.hovered {
            Color::white(0.96)
        } else {
            Color::white(0.84)
        };
        d2d.draw_icon(
            IconId::Smartphone,
            Rect::new(phone_r.x + 11.0, phone_r.center_y() - 6.0, 12.0, 12.0),
            ph_fg,
            1.85,
            1.0,
        );
        d2d.draw_text(
            "Phone",
            Rect::new(phone_r.x + 23.0, phone_r.y, phone_r.w - 30.0, phone_r.h),
            &TextStyle::default()
                .size(10.5)
                .semibold()
                .color(ph_fg)
                .center()
                .vcenter(),
        );
        if phone_share.running {
            let dot_col = if !phone_share.asking.is_empty() {
                Color::rgb(251, 191, 36)
            } else {
                Color::rgb(48, 209, 88)
            };
            d2d.fill_circle(phone_r.right() - 7.0, phone_r.y + 6.5, 2.5, dot_col);
        }
        if ph_hit.clicked {
            state.phone_open = !state.phone_open;
            state.view_dir = if state.phone_open { 1.0 } else { -1.0 };
            state.view_anim = 0.0;
            state.search_open = false;
            hits.focused_input = None;
            if state.phone_open && !phone_share.running {
                phone_ctrl.start(store.clone(), ui.clone(), rt);
            }
        }

        // Right-aligned hint next to Phone pill
        let hint_x = seg_r.right() + 10.0;
        let hint_w = (phone_r.x - 10.0 - hint_x).max(40.0);
        let total_files = shelf.len();
        let hint_txt = if state.phone_open {
            if phone_share.running {
                format!(
                    "{} {}",
                    tr(is_id, "Received from phone:", "Diterima dari HP:"),
                    phone_share.received_total
                )
            } else {
                tr(is_id, "Wi-Fi Phone Transfer", "Transfer File via Wi-Fi").to_string()
            }
        } else if total_files > 0 {
            format!(
                "{} file · {}",
                total_files,
                tr(is_id, "click to open, or drag into any app", "klik buka, atau drag ke app")
            )
        } else {
            tr(
                is_id,
                "drag files here, or click Phone to send",
                "tarik file ke sini, atau klik Phone",
            )
            .to_string()
        };
        d2d.draw_text(
            &hint_txt,
            Rect::new(hint_x, hdr.y, hint_w, hdr.h),
            &TextStyle::default()
                .size(10.5)
                .color(Color::white(0.48))
                .right()
                .vcenter()
                .ellipsis(),
        );
    }

    // Smooth view transition when switching Clipboard <-> Files or opening Phone panel
    state.view_anim = (state.view_anim + input.dt * 6.0).min(1.0);
    let phone_target = if state.sub == FilesSubTab::Files && state.phone_open {
        1.0
    } else {
        0.0
    };
    smooth_var(&mut state.phone_anim, phone_target, 14.0, input.dt);

    let v_ease = 1.0 - (1.0 - state.view_anim).powi(3);
    let slide_dx = (1.0 - v_ease) * 14.0 * state.view_dir;

    let strip_h = (notch_rect.bottom() - (notch_rect.y + 72.0) - 10.0).max(112.0);
    let strip = Rect::new(
        notch_rect.x + 14.0 + slide_dx,
        notch_rect.y + 72.0,
        notch_rect.w - 28.0,
        strip_h,
    );
    if files_drag_over {
        d2d.fill_rounded_rect(strip, 16.0, accent.with_alpha(0.14));
        d2d.stroke_rounded_rect(strip, 16.0, 1.5, accent.with_alpha(0.75));
        d2d.draw_text(
            tr(
                is_id,
                "Drop files here to save to SelaBar Shelf",
                "Lepaskan file di sini untuk disimpan ke Shelf",
            ),
            strip,
            &TextStyle::default()
                .size(12.5)
                .semibold()
                .color(Color::white(0.95))
                .center()
                .vcenter(),
        );
        return;
    }

    let pushed_fade = d2d.push_opacity_layer(strip, v_ease);
    if state.sub == FilesSubTab::Clipboard {
        draw_clipboard_cards(d2d, hits, strip, clips, pins, is_id, state, store, ui, rt, input);
    } else if state.phone_open {
        draw_phone_share(
            d2d,
            hits,
            strip,
            is_id,
            accent,
            phone_share,
            phone_ctrl,
            state,
            store,
            ui,
            rt,
            input,
        );
    } else {
        draw_file_cards(
            d2d,
            hits,
            strip,
            shelf,
            pins,
            search_hits,
            is_id,
            accent,
            phone_share,
            phone_ctrl,
            state,
            store,
            ui,
            rt,
            input,
        );
    }
    if pushed_fade {
        d2d.pop_layer();
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_clipboard_cards(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    strip: Rect,
    clips: &[ClipboardEntry],
    pins: &[String],
    is_id: bool,
    state: &mut FilesTabState,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    let q = if state.search_open {
        state.search_input.text.trim().to_lowercase()
    } else {
        String::new()
    };
    let mut items: Vec<(usize, &ClipboardEntry, bool)> = clips
        .iter()
        .enumerate()
        .filter(|(_, c)| match state.filter {
            ClipTypeFilter::All => true,
            ClipTypeFilter::Text => c.image.is_empty() && !is_link_clip(c) && !is_file_clip(c),
            ClipTypeFilter::Link => is_link_clip(c),
            ClipTypeFilter::Image => !c.image.is_empty() || c.kind == "image",
            ClipTypeFilter::File => is_file_clip(c),
        })
        .filter(|(_, c)| {
            if q.is_empty() {
                true
            } else if !c.image.is_empty() {
                "gambar image screenshot".contains(&q)
            } else {
                c.text.to_lowercase().contains(&q)
            }
        })
        .map(|(i, c)| {
            let p = pins.iter().any(|k| k == &clip_pin_key(c));
            (i, c, p)
        })
        .collect();

    items.sort_by_key(|&(_, _, pinned)| !pinned);

    if items.is_empty() {
        d2d.draw_text(
            tr(
                is_id,
                "Clipboard history is empty.\nCopy text, links, or screenshots anytime.",
                "Riwayat clipboard masih kosong.\nSalin teks, link, atau screenshot untuk muncul di sini.",
            ),
            strip,
            &TextStyle::default()
                .size(11.5)
                .color(Color::white(0.42))
                .center()
                .vcenter(),
        );
        return;
    }

    let cw = 152.0;
    let gap = 10.0;
    let total_w = items.len() as f32 * (cw + gap) - gap;
    state.scroll.update_bounds(strip.w, total_w, input);
    state.scroll.handle_wheel(strip, true, input);

    d2d.push_clip_rect(strip);
    let mut x = strip.x - state.scroll.offset;
    for (orig_idx, entry, is_pinned) in items {
        let base_card = Rect::new(x, strip.y + 5.0, cw, 102.0);
        if base_card.right() >= strip.x && base_card.x <= strip.right() {
            let raw_hov = input.mouse_inside
                && strip.contains(input.mouse_x, input.mouse_y)
                && base_card.contains(input.mouse_x, input.mouse_y);
            let hov = hover_factor(
                &mut state.item_hover,
                &format!("clip_{}", orig_idx),
                raw_hov,
                input.dt,
            );
            let card = Rect::new(x, base_card.y - 2.0 * hov, cw, 102.0);
            let copied_here = state.copy_flash_idx == Some(orig_idx)
                && input.now_ms < state.copy_flash_until_ms;

            let ch = hits.register(
                format!("clip_card_{}", orig_idx),
                base_card,
                CursorKind::Pointer,
                Some(tr(is_id, "Click to copy again", "Klik untuk salin ulang").to_string()),
                input,
            );

            let age = format_relative_age(entry.at, is_id);

            if !entry.image.is_empty() {
                // FRAMELESS image card (no box, no padding, no stroke around image)
                d2d.draw_image(&entry.image, card, 14.0, 0.94 + 0.06 * hov, true);
                if copied_here {
                    d2d.stroke_rounded_rect(card, 14.0, 1.5, Color::rgb(52, 211, 153));
                } else if is_pinned {
                    d2d.stroke_rounded_rect(card, 14.0, 1.2, Color::rgba(56, 189, 248, 0.72));
                }
                if hov > 0.08 {
                    let age_r = Rect::new(card.x + 7.0, card.y + 7.0, 34.0, 16.0);
                    d2d.fill_rounded_rect(age_r, 8.0, Color::rgba(12, 14, 18, 0.68 * hov));
                    d2d.draw_text(
                        &age,
                        age_r,
                        &TextStyle::default()
                            .size(9.0)
                            .medium()
                            .color(Color::white(0.90 * hov))
                            .center()
                            .vcenter(),
                    );
                }
            } else {
                d2d.fill_rounded_rect(
                    card,
                    14.0,
                    Color::white(0.055 + 0.045 * hov),
                );
                let border = if copied_here {
                    Color::rgb(52, 211, 153)
                } else if is_pinned {
                    Color::rgba(56, 189, 248, 0.55)
                } else {
                    Color::white(0.06 + 0.11 * hov)
                };
                d2d.stroke_rounded_rect(card, 14.0, 1.0, border);

                if is_link_clip(entry) {
                    let meet = system::detect_meeting_link(&entry.text);
                    let tag_col = if meet.is_some() {
                        Color::rgb(96, 165, 250)
                    } else {
                        Color::rgb(56, 189, 248)
                    };
                    d2d.draw_icon(
                        if meet.is_some() { IconId::Video } else { IconId::Link },
                        Rect::new(card.x + 11.0, card.y + 10.5, 11.5, 11.5),
                        tag_col,
                        1.9,
                        1.0,
                    );
                    d2d.draw_text(
                        &age,
                        Rect::new(card.x + 26.0, card.y + 9.0, 44.0, 14.0),
                        &TextStyle::default()
                            .size(9.5)
                            .medium()
                            .color(Color::white(0.55))
                            .vcenter(),
                    );
                    let (host, disp) = extract_link_host_and_path(&entry.text);
                    d2d.draw_text(
                        &host,
                        Rect::new(card.x + 11.0, card.y + 30.0, card.w - 22.0, 16.0),
                        &TextStyle::default()
                            .size(11.5)
                            .bold()
                            .color(Color::white(0.96))
                            .ellipsis(),
                    );
                    let url_h = if meet.is_some() { 26.0 } else { 44.0 };
                    d2d.draw_text(
                        &disp,
                        Rect::new(card.x + 11.0, card.y + 47.0, card.w - 22.0, url_h),
                        &TextStyle::default()
                            .size(10.5)
                            .color(Color::white(0.56))
                            .line_height(13.5),
                    );
                    if let Some(lk) = meet {
                        let jr = Rect::new(card.right() - 48.0, card.bottom() - 22.0, 40.0, 17.0);
                        let jh = hits.register(
                            format!("clip_join_{}", orig_idx),
                            jr,
                            CursorKind::Pointer,
                            Some(format!("Join {}", lk.provider.label())),
                            input,
                        );
                        d2d.fill_rounded_rect(
                            jr,
                            6.0,
                            if jh.hovered {
                                Color::rgb(59, 130, 246)
                            } else {
                                Color::rgb(37, 99, 235)
                            },
                        );
                        d2d.draw_text(
                            "Join",
                            jr,
                            &TextStyle::default()
                                .size(9.5)
                                .bold()
                                .color(Color::white(0.98))
                                .center()
                                .vcenter(),
                        );
                        if jh.clicked {
                            let lc = lk.clone();
                            rt.spawn(async move {
                                let _ = system::join_meeting_smart(lc).await;
                            });
                            x += cw + gap;
                            continue;
                        }
                    }
                } else {
                    let is_f = is_file_clip(entry);
                    let is_secret = entry.kind == clipboard::KIND_SECRET;
                    d2d.draw_icon(
                        if is_secret {
                            IconId::Lock
                        } else if is_f {
                            IconId::FileText
                        } else {
                            IconId::AlignLeft
                        },
                        Rect::new(card.x + 11.0, card.y + 10.5, 11.0, 11.0),
                        Color::white(0.55),
                        1.85,
                        1.0,
                    );
                    d2d.draw_text(
                        &age,
                        Rect::new(card.x + 26.0, card.y + 9.0, 44.0, 14.0),
                        &TextStyle::default()
                            .size(9.5)
                            .medium()
                            .color(Color::white(0.55))
                            .vcenter(),
                    );
                    let masked = is_secret.then(|| {
                        format!("{}\n{}", tr(is_id, "Password", "Kata sandi"), clipboard::mask_secret(&entry.text))
                    });
                    d2d.draw_text(
                        masked.as_deref().unwrap_or(&entry.text),
                        Rect::new(card.x + 11.0, card.y + 30.0, card.w - 22.0, 62.0),
                        &TextStyle::default()
                            .size(11.0)
                            .color(Color::white(0.90))
                            .line_height(14.5),
                    );
                }
            }

            if copied_here {
                d2d.fill_rounded_rect(
                    Rect::new(card.x + 28.0, card.bottom() - 22.0, card.w - 56.0, 16.0),
                    8.0,
                    Color::rgba(52, 211, 153, 0.94),
                );
                d2d.draw_text(
                    tr(is_id, "Copied", "Disalin"),
                    Rect::new(card.x + 28.0, card.bottom() - 22.0, card.w - 56.0, 16.0),
                    &TextStyle::default()
                        .size(9.5)
                        .bold()
                        .color(Color::black(0.95))
                        .center()
                        .vcenter(),
                );
            }

            let pin_r = Rect::new(card.right() - 44.0, card.y + 6.0, 18.0, 18.0);
            let del_r = Rect::new(card.right() - 24.0, card.y + 6.0, 18.0, 18.0);
            let pin_id = format!("clip_pin_{}", orig_idx);
            let del_id = format!("clip_del_{}", orig_idx);
            let pin_hit = hits.register(pin_id.clone(), pin_r, CursorKind::Pointer, None, input);
            let del_hit = hits.register(del_id.clone(), del_r, CursorKind::Pointer, None, input);
            let pressed_here = hits
                .pressed_id
                .as_deref()
                .map(|pid| pid == pin_id || pid == del_id)
                .unwrap_or(false);
            let show_actions = raw_hov || is_pinned || pressed_here;
            if show_actions {
                draw_icon_btn(
                    d2d,
                    hits,
                    &pin_id,
                    pin_r,
                    IconId::Pin,
                    10.5,
                    if is_pinned { Color::rgb(56, 189, 248) } else { Color::white(0.72) },
                    Color::black(0.60),
                    Some(if is_pinned { "Unpin" } else { "Pin item" }),
                    input,
                );
                if raw_hov || pressed_here {
                    draw_icon_btn(
                        d2d,
                        hits,
                        &del_id,
                        del_r,
                        IconId::Close,
                        10.5,
                        Color::white(0.78),
                        Color::rgba(239, 68, 68, 0.78),
                        Some("Delete"),
                        input,
                    );
                }
            }
            if pin_hit.clicked {
                let key = clip_pin_key(entry);
                let mut next_pins = pins.to_vec();
                if let Some(pos) = next_pins.iter().position(|p| p == &key) {
                    next_pins.remove(pos);
                } else {
                    next_pins.push(key);
                }
                if let Ok(v) = serde_json::to_value(next_pins) {
                    store.set(Some(ui), "pins", v);
                }
            }
            if del_hit.clicked {
                let mut next = clips.to_vec();
                next.remove(orig_idx);
                if let Ok(v) = serde_json::to_value(next) {
                    store.set(Some(ui), "clipboardHistory", v);
                }
            }
            if ch.clicked {
                copy_clip_entry(entry);
                state.copy_flash_idx = Some(orig_idx);
                state.copy_flash_until_ms = input.now_ms + 1100;
            }
        }
        x += cw + gap;
    }
    d2d.pop_clip_rect();
    state.scroll.draw_h_bar(d2d, strip, input);
}

#[allow(clippy::too_many_arguments)]
fn draw_file_cards(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    strip: Rect,
    shelf: &[String],
    pins: &[String],
    search_hits: &[FileHit],
    is_id: bool,
    accent: Color,
    phone_share: &PhoneShareSnapshot,
    phone_ctrl: &Arc<PhoneShareController>,
    state: &mut FilesTabState,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    let q = if state.search_open {
        state.search_input.text.trim().to_lowercase()
    } else {
        String::new()
    };
    let mut dead_shelf_paths: Vec<String> = Vec::new();
    for p in shelf {
        if !state.file_info_cache.contains_key(p) {
            if state.file_info_cache.len() >= 96 {
                state.file_info_cache.clear();
            }
            state
                .file_info_cache
                .insert(p.clone(), system::describe_file(p));
        }
        if state.file_info_cache.get(p).and_then(|o| o.as_ref()).is_none() {
            dead_shelf_paths.push(p.clone());
        }
    }
    if !dead_shelf_paths.is_empty() {
        let kept_shelf: Vec<String> = shelf
            .iter()
            .filter(|p| !dead_shelf_paths.iter().any(|d| d.eq_ignore_ascii_case(p)))
            .cloned()
            .collect();
        for d in &dead_shelf_paths {
            state.file_info_cache.remove(d);
        }
        if let Ok(v) = serde_json::to_value(kept_shelf) {
            store.set(Some(ui), "shelf", v);
        }
    }

    let mut paths: Vec<(String, bool, bool)> = Vec::new();
    for p in shelf {
        if dead_shelf_paths.iter().any(|d| d.eq_ignore_ascii_case(p)) {
            continue;
        }
        if q.is_empty() || p.to_lowercase().contains(&q) {
            let pinned = pins.iter().any(|k| k == &file_pin_key(p));
            paths.push((p.clone(), true, pinned));
        }
    }
    for h in search_hits {
        if !h.path.is_empty()
            && !shelf.contains(&h.path)
            && (q.is_empty() || h.path.to_lowercase().contains(&q))
        {
            paths.push((h.path.clone(), false, false));
        }
    }
    paths.sort_by_key(|(_, _, pinned)| !*pinned);

    if paths.is_empty() {
        let msg = tr(
            is_id,
            "Drag files here to keep them on your Shelf, or send from your Phone",
            "Tarik file ke sini ke Shelf, atau kirim langsung dari HP lewat tombol Phone",
        );
        d2d.draw_icon(
            IconId::Upload,
            Rect::new(strip.center_x() - 10.0, strip.y + 18.0, 20.0, 20.0),
            Color::white(0.45),
            1.8,
            1.0,
        );
        d2d.draw_text(
            msg,
            Rect::new(strip.x + 16.0, strip.y + 44.0, strip.w - 32.0, 20.0),
            &TextStyle::default()
                .size(11.0)
                .color(Color::white(0.48))
                .center()
                .vcenter(),
        );
        let btn_r = Rect::new(strip.center_x() - 62.0, strip.y + 70.0, 124.0, 24.0);
        if draw_pill_btn(
            d2d,
            hits,
            "files_empty_phone",
            btn_r,
            tr(is_id, "Send from Phone", "Kirim dari HP"),
            false,
            Some(accent),
            input,
        ) {
            state.phone_open = true;
            state.view_dir = 1.0;
            state.view_anim = 0.0;
            if !phone_share.running {
                phone_ctrl.start(store.clone(), ui.clone(), rt);
            }
        }
        return;
    }

    let cw = 86.0;
    let gap = 12.0;
    let total_w = paths.len() as f32 * (cw + gap) - gap;
    state.scroll.update_bounds(strip.w, total_w, input);
    state.scroll.handle_wheel(strip, true, input);

    if !input.left_down {
        state.drag_candidate = None;
    }

    d2d.push_clip_rect(strip);
    let mut x = strip.x - state.scroll.offset;
    for (idx, (path, is_shelf, is_pinned)) in paths.iter().enumerate() {
        let slot = Rect::new(x, strip.y + 2.0, cw, 108.0);
        if slot.right() >= strip.x && slot.x <= strip.right() {
            if !state.file_info_cache.contains_key(path) {
                if state.file_info_cache.len() >= 96 {
                    state.file_info_cache.clear();
                }
                state
                    .file_info_cache
                    .insert(path.clone(), system::describe_file(path));
            }
            let info = state.file_info_cache.get(path).and_then(|o| o.as_ref());
            let name = info
                .map(|i| i.name.as_str())
                .unwrap_or_else(|| {
                    std::path::Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(path)
                });
            let is_dir = info.map(|i| i.is_dir).unwrap_or(false);
            let thumb = info.and_then(|i| i.thumb.as_deref());

            let raw_hov = input.mouse_inside
                && strip.contains(input.mouse_x, input.mouse_y)
                && slot.contains(input.mouse_x, input.mouse_y);
            let hov = hover_factor(
                &mut state.item_hover,
                &format!("file_{}", idx),
                raw_hov,
                input.dt,
            );

            let ch = hits.register(
                format!("file_card_{}", idx),
                slot,
                CursorKind::Pointer,
                Some(format!(
                    "{}\nDrag out: attach/upload • Click: open • Right-click: Explorer",
                    path
                )),
                input,
            );

            // Spring drop-in & emerald arrival highlight for newly uploaded phone files
            let is_phone_arrived = state
                .phone_arrived_path
                .as_deref()
                .map(|p| p == path.as_str())
                .unwrap_or(false)
                && input.now_ms < state.phone_arrived_until_ms;
            let (arrive_y, arrive_fade, arrive_el) = if is_phone_arrived {
                let el = input.now_ms.saturating_sub(state.phone_arrived_at_ms) as f32 / 1000.0;
                let rem = state.phone_arrived_until_ms.saturating_sub(input.now_ms) as f32 / 1000.0;
                let fade = (rem / 0.55).clamp(0.0, 1.0);
                let bounce_t = (el / 0.52).clamp(0.0, 1.0);
                let y_off = if bounce_t < 1.0 {
                    -18.0 * (1.0 - bounce_t).powi(2) * (bounce_t * std::f32::consts::PI * 1.8).cos()
                } else {
                    0.0
                };
                (y_off, fade, el)
            } else {
                (0.0, 0.0, 99.0)
            };

            // 100% FRAMELESS artwork directly on the notch surface (matches Photo 2!)
            let thumb_r = Rect::new(
                slot.center_x() - 30.0,
                strip.y + 8.0 - 2.5 * hov + arrive_y,
                60.0,
                60.0,
            );
            if is_phone_arrived {
                let emerald = Color::rgb(52, 211, 153);
                // Expanding arrival shockwave ring (0..780ms)
                let wave_t = (arrive_el / 0.78).clamp(0.0, 1.0);
                if wave_t < 1.0 {
                    let expand = 16.0 * (1.0 - (1.0 - wave_t).powi(3));
                    let ring_r = Rect::new(
                        thumb_r.x - expand * 0.5,
                        thumb_r.y - expand * 0.5,
                        thumb_r.w + expand,
                        thumb_r.h + expand,
                    );
                    d2d.stroke_rounded_rect(
                        ring_r,
                        13.0 + expand * 0.35,
                        1.8,
                        emerald.with_alpha((1.0 - wave_t) * 0.72),
                    );
                }
                d2d.fill_radial_glow(
                    thumb_r.center_x(),
                    thumb_r.center_y(),
                    44.0,
                    44.0,
                    emerald.with_alpha(0.24 * arrive_fade),
                    emerald.with_alpha(0.0),
                );
            }
            if let Some(t) = thumb {
                d2d.draw_image(t, thumb_r, 13.0, 0.96 + 0.04 * hov, true);
                if is_phone_arrived {
                    d2d.stroke_rounded_rect(
                        thumb_r,
                        13.0,
                        1.8,
                        Color::rgba(52, 211, 153, 0.90 * arrive_fade),
                    );
                } else if *is_pinned {
                    d2d.stroke_rounded_rect(thumb_r, 13.0, 1.3, Color::rgba(56, 189, 248, 0.72));
                }
            } else {
                let ext = std::path::Path::new(path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                draw_file_type_logo(
                    d2d,
                    &mut state.icon_rasters,
                    Rect::new(slot.center_x() - 28.0, thumb_r.y + 2.0, 56.0, 56.0),
                    ext,
                    is_dir,
                );
                if is_phone_arrived {
                    d2d.stroke_rounded_rect(
                        thumb_r,
                        13.0,
                        1.8,
                        Color::rgba(52, 211, 153, 0.90 * arrive_fade),
                    );
                }
            }

            if is_phone_arrived && arrive_fade > 0.04 {
                let badge_r = Rect::new(
                    thumb_r.center_x() - 26.0,
                    thumb_r.bottom() - 15.0,
                    52.0,
                    15.0,
                );
                d2d.fill_rounded_rect(badge_r, 7.5, Color::rgba(16, 185, 129, 0.94 * arrive_fade));
                d2d.draw_text(
                    tr(is_id, "New ✓", "Masuk ✓"),
                    badge_r,
                    &TextStyle::default()
                        .size(8.5)
                        .bold()
                        .color(Color::rgba(255, 255, 255, 0.98 * arrive_fade))
                        .center()
                        .vcenter()
                        .nowrap(),
                );
            }

            // Filename wrapped cleanly over 2 centered lines below thumbnail
            d2d.draw_text(
                name,
                Rect::new(slot.x + 2.0, thumb_r.bottom() + 7.0, slot.w - 4.0, 28.0),
                &TextStyle::default()
                    .size(10.5)
                    .medium()
                    .color(Color::white(0.86 + 0.12 * hov))
                    .line_height(13.0)
                    .center(),
            );

            let pin_r = Rect::new(thumb_r.x - 4.0, thumb_r.y - 4.0, 18.0, 18.0);
            let del_r = Rect::new(thumb_r.right() - 9.0, thumb_r.y - 5.0, 18.0, 18.0);
            let pin_id = format!("file_pin_{}", idx);
            let del_id = format!("file_del_{}", idx);
            let (pin_hit, del_hit) = if *is_shelf {
                (
                    hits.register(pin_id.clone(), pin_r, CursorKind::Pointer, None, input),
                    hits.register(del_id.clone(), del_r, CursorKind::Pointer, None, input),
                )
            } else {
                (
                    crate::ui::widgets::HitResult::default(),
                    crate::ui::widgets::HitResult::default(),
                )
            };

            // Floating circular 'x' badge on top-right corner of every Shelf item (Photo 2)
            if *is_shelf {
                let del_bg = if del_hit.hovered {
                    Color::rgba(239, 68, 68, 0.92)
                } else {
                    Color::rgba(46, 50, 58, 0.92)
                };
                d2d.fill_circle(del_r.center_x(), del_r.center_y(), 8.8, del_bg);
                d2d.stroke_circle(
                    del_r.center_x(),
                    del_r.center_y(),
                    8.8,
                    1.0,
                    Color::white(if del_hit.hovered { 0.32 } else { 0.14 }),
                );
                d2d.draw_icon(
                    IconId::Close,
                    Rect::new(del_r.center_x() - 4.2, del_r.center_y() - 4.2, 8.4, 8.4),
                    Color::white(0.95),
                    2.1,
                    1.0,
                );
            }

            let pressed_here = hits
                .pressed_id
                .as_deref()
                .map(|pid| pid == pin_id || pid == del_id)
                .unwrap_or(false);
            if *is_shelf && (raw_hov || *is_pinned || pressed_here) {
                draw_icon_btn(
                    d2d,
                    hits,
                    &pin_id,
                    pin_r,
                    IconId::Pin,
                    10.0,
                    if *is_pinned { Color::rgb(56, 189, 248) } else { Color::white(0.70) },
                    Color::rgba(20, 24, 30, 0.78),
                    Some(if *is_pinned { "Unpin" } else { "Pin item" }),
                    input,
                );
            }

            if pin_hit.clicked {
                let key = file_pin_key(path);
                let mut next_pins = pins.to_vec();
                if let Some(pos) = next_pins.iter().position(|p| p == &key) {
                    next_pins.remove(pos);
                } else {
                    next_pins.push(key);
                }
                if let Ok(v) = serde_json::to_value(next_pins) {
                    store.set(Some(ui), "pins", v);
                }
            }
            if del_hit.clicked {
                let next: Vec<String> = shelf
                    .iter()
                    .filter(|p| p.as_str() != path.as_str())
                    .cloned()
                    .collect();
                if let Ok(v) = serde_json::to_value(next) {
                    store.set(Some(ui), "shelf", v);
                }
            }
            if ch.pressed && !(pin_hit.hovered || del_hit.hovered) {
                state.drag_candidate = Some((path.clone(), input.mouse_x, input.mouse_y));
            }
            if input.left_down {
                if let Some((ref dp, sx, sy)) = state.drag_candidate {
                    if dp == path
                        && (input.mouse_x - sx).hypot(input.mouse_y - sy) >= 6.0
                        && std::path::Path::new(dp).exists()
                    {
                        state.pending_drag_out = Some(dp.clone());
                        state.suppress_click_path = Some(dp.clone());
                        state.drag_candidate = None;
                    }
                }
            }
            if ch.clicked {
                if state.suppress_click_path.as_deref() == Some(path.as_str()) {
                    state.suppress_click_path = None;
                } else if !(pin_hit.hovered || del_hit.hovered) {
                    system::open_path_async(path);
                }
            } else if ch.right_clicked {
                system::reveal_path_async(path);
            }
        }
        x += cw + gap;
    }
    d2d.pop_clip_rect();
    state.scroll.draw_h_bar(d2d, strip, input);
}

#[allow(clippy::too_many_arguments)]
fn draw_phone_share(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    strip: Rect,
    is_id: bool,
    accent: Color,
    snap: &PhoneShareSnapshot,
    ctrl: &Arc<PhoneShareController>,
    state: &mut FilesTabState,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    if !snap.running {
        let card = strip.inset(0.0, 4.0);
        d2d.fill_rounded_rect(card, 16.0, Color::white(0.04));
        d2d.stroke_rounded_rect(card, 16.0, 1.0, Color::white(0.09));

        let badge_cx = card.x + 36.0;
        let badge_cy = card.center_y();
        d2d.fill_circle(badge_cx, badge_cy, 22.0, accent.with_alpha(0.18));
        d2d.draw_icon(
            IconId::Smartphone,
            Rect::new(badge_cx - 10.0, badge_cy - 10.0, 20.0, 20.0),
            accent,
            1.9,
            1.0,
        );

        let tx = card.x + 70.0;
        let tw = (card.w - 208.0).max(160.0);
        d2d.draw_text(
            tr(is_id, "Share Shelf with Phone", "Kirim File HP <-> Laptop"),
            Rect::new(tx, card.center_y() - 20.0, tw, 18.0),
            &TextStyle::default()
                .size(13.0)
                .semibold()
                .color(Color::white(0.95))
                .vcenter(),
        );
        let sub = if !snap.error.is_empty() {
            snap.error.as_str()
        } else {
            tr(
                is_id,
                "Transfer files over local Wi-Fi via QR code · No cables or cloud",
                "Scan QR di Wi-Fi yang sama · Masuk ke Shelf & unduh file laptop",
            )
        };
        d2d.draw_text(
            sub,
            Rect::new(tx, card.center_y() + 2.0, tw, 28.0),
            &TextStyle::default()
                .size(10.5)
                .color(if snap.error.is_empty() {
                    Color::white(0.54)
                } else {
                    Color::rgb(252, 165, 165)
                })
                .line_height(14.0),
        );

        let start_r = Rect::new(card.right() - 126.0, card.center_y() - 15.0, 110.0, 30.0);
        if draw_pill_btn(
            d2d,
            hits,
            "phone_share_start",
            start_r,
            tr(is_id, "Start Wi-Fi Share", "Mulai Berbagi"),
            true,
            Some(accent),
            input,
        ) {
            ctrl.start(store.clone(), ui.clone(), rt);
        }
        return;
    }

    // Active Wi-Fi sharing layout: QR code on left + status / pairing requests / steps on right
    let qr_box_sz = strip.h.min(134.0);
    let qr_card = Rect::new(strip.x, strip.y + (strip.h - qr_box_sz) * 0.5, qr_box_sz, qr_box_sz);
    d2d.fill_rounded_rect(qr_card, 12.0, Color::rgb(250, 250, 252));
    if snap.qr_size > 0 && snap.qr_modules.len() == snap.qr_size * snap.qr_size {
        let pad = 8.0;
        let inner_sz = qr_box_sz - pad * 2.0;
        let cell = (inner_sz / snap.qr_size as f32).max(1.0);
        let dark = Color::rgb(12, 13, 18);
        for row in 0..snap.qr_size {
            for col in 0..snap.qr_size {
                if snap.qr_modules[row * snap.qr_size + col] {
                    let rx = qr_card.x + pad + col as f32 * cell;
                    let ry = qr_card.y + pad + row as f32 * cell;
                    d2d.fill_rect(Rect::new(rx, ry, cell + 0.35, cell + 0.35), dark);
                }
            }
        }
    }

    let rx = qr_card.right() + 14.0;
    let rw = (strip.right() - rx).max(180.0);

    // Top row: Live status + Copy Link + Stop button
    d2d.fill_circle(rx + 4.0, strip.y + 11.0, 3.2, Color::rgb(48, 209, 88));
    d2d.draw_text(
        &format!("Wi-Fi Aktif · {}", snap.lan_ip),
        Rect::new(rx + 12.0, strip.y + 2.0, (rw - 146.0).max(80.0), 18.0),
        &TextStyle::default()
            .size(11.5)
            .semibold()
            .color(Color::white(0.92))
            .vcenter()
            .ellipsis(),
    );

    let stop_r = Rect::new(strip.right() - 56.0, strip.y, 56.0, 22.0);
    if draw_pill_btn(
        d2d,
        hits,
        "phone_share_stop",
        stop_r,
        "Stop",
        false,
        Some(Color::rgb(239, 68, 68)),
        input,
    ) {
        ctrl.stop(ui);
        state.phone_open = false;
        return;
    }
    let copy_r = Rect::new(stop_r.x - 94.0, strip.y, 88.0, 22.0);
    if crate::ui::widgets::draw_copy_btn(
        d2d,
        hits,
        "phone_share_copy",
        copy_r,
        "Copy URL",
        input,
    ) {
        let _ = clipboard::copy_text_silent(&snap.url);
        hits.mark_copied("phone_share_copy", input.now_ms);
        state.phone_link_copied_until_ms = input.now_ms + 1_200;
    }

    let body_y = strip.y + 28.0;
    let body_h = (strip.bottom() - body_y - 20.0).max(60.0);

    if let Some(peer) = snap.asking.first() {
        let req_r = Rect::new(rx, body_y, rw, body_h.min(78.0));
        d2d.fill_rounded_rect(req_r, 12.0, Color::rgba(251, 191, 36, 0.12));
        d2d.stroke_rounded_rect(req_r, 12.0, 1.0, Color::rgba(251, 191, 36, 0.40));
        d2d.draw_text(
            &format!("{} ({}) ingin terhubung", peer.device, peer.address),
            Rect::new(req_r.x + 12.0, req_r.y + 8.0, req_r.w - 24.0, 16.0),
            &TextStyle::default()
                .size(11.0)
                .semibold()
                .color(Color::white(0.95))
                .ellipsis(),
        );
        d2d.draw_text(
            &format!("Kode: {}", peer.code),
            Rect::new(req_r.x + 12.0, req_r.y + 30.0, 120.0, 26.0),
            &TextStyle::default()
                .size(16.0)
                .bold()
                .color(Color::rgb(253, 224, 71))
                .vcenter(),
        );
        let deny_r = Rect::new(req_r.right() - 72.0, req_r.bottom() - 32.0, 62.0, 24.0);
        let allow_r = Rect::new(deny_r.x - 74.0, req_r.bottom() - 32.0, 68.0, 24.0);
        if draw_pill_btn(
            d2d,
            hits,
            &format!("phone_allow_{}", peer.id),
            allow_r,
            tr(is_id, "Allow", "Izinkan"),
            true,
            Some(Color::rgb(48, 209, 88)),
            input,
        ) {
            ctrl.answer_peer(&peer.id, true);
        }
        if draw_pill_btn(
            d2d,
            hits,
            &format!("phone_deny_{}", peer.id),
            deny_r,
            tr(is_id, "Deny", "Tolak"),
            false,
            Some(Color::rgb(239, 68, 68)),
            input,
        ) {
            ctrl.answer_peer(&peer.id, false);
        }
    } else if !snap.connected.is_empty() {
        let mut cy = body_y + 2.0;
        for peer in snap.connected.iter().take(2) {
            let row_r = Rect::new(rx, cy, rw, 34.0);
            d2d.fill_rounded_rect(row_r, 10.0, Color::white(0.055));
            d2d.fill_circle(row_r.x + 12.0, row_r.center_y(), 3.2, Color::rgb(48, 209, 88));
            let label = format!(
                "{} · {} ({} file)",
                peer.device, peer.address, peer.uploaded_count
            );
            d2d.draw_text(
                &label,
                Rect::new(row_r.x + 22.0, row_r.y, row_r.w - 52.0, row_r.h),
                &TextStyle::default()
                    .size(11.0)
                    .medium()
                    .color(Color::white(0.90))
                    .vcenter()
                    .ellipsis(),
            );
            if draw_icon_btn(
                d2d,
                hits,
                &format!("phone_rem_{}", peer.id),
                Rect::new(row_r.right() - 24.0, row_r.center_y() - 9.0, 18.0, 18.0),
                IconId::Close,
                10.5,
                Color::white(0.65),
                Color::rgba(239, 68, 68, 0.35),
                Some("Disconnect phone"),
                input,
            ) {
                ctrl.remove_peer(&peer.id);
            }
            cy += 38.0;
        }
        let arrived_active = input.now_ms < state.phone_arrived_until_ms
            && !state.phone_arrived_name.is_empty();
        if arrived_active {
            let el_s = input.now_ms.saturating_sub(state.phone_arrived_at_ms) as f32 / 1000.0;
            let rem_s = state.phone_arrived_until_ms.saturating_sub(input.now_ms) as f32 / 1000.0;
            let fade = (rem_s / 0.45).clamp(0.0, 1.0);
            let slide_y = (1.0 - (el_s / 0.28).clamp(0.0, 1.0)).powi(2) * -8.0;
            let emerald = Color::rgb(52, 211, 153);
            let toast_r = Rect::new(rx, cy + 2.0 + slide_y, rw, 30.0);
            d2d.fill_rounded_rect(toast_r, 9.0, emerald.with_alpha(0.15 * fade));
            d2d.stroke_rounded_rect(toast_r, 9.0, 1.0, emerald.with_alpha(0.45 * fade));

            let icx = toast_r.x + 15.0;
            let icy = toast_r.center_y();
            let ring_t = (el_s / 0.72).clamp(0.0, 1.0);
            if ring_t < 1.0 {
                d2d.stroke_circle(
                    icx,
                    icy,
                    7.0 + 9.0 * ring_t,
                    1.2,
                    emerald.with_alpha((1.0 - ring_t) * 0.65),
                );
            }
            d2d.fill_circle(icx, icy, 7.5, emerald.with_alpha(0.24 * fade));
            d2d.draw_icon(
                IconId::Check,
                Rect::new(icx - 4.8, icy - 4.8, 9.6, 9.6),
                emerald.with_alpha(fade),
                2.2,
                1.0,
            );
            let msg = if is_id {
                format!("{} masuk ke Shelf", state.phone_arrived_name)
            } else {
                format!("{} saved to Shelf", state.phone_arrived_name)
            };
            let view_w = 56.0;
            d2d.draw_text(
                &msg,
                Rect::new(
                    toast_r.x + 28.0,
                    toast_r.y,
                    (toast_r.w - view_w - 36.0).max(60.0),
                    toast_r.h,
                ),
                &TextStyle::default()
                    .size(10.5)
                    .semibold()
                    .color(Color::rgba(209, 250, 229, 0.96 * fade))
                    .vcenter()
                    .nowrap()
                    .ellipsis(),
            );
            let view_r = Rect::new(
                toast_r.right() - view_w - 6.0,
                toast_r.center_y() - 9.5,
                view_w,
                19.0,
            );
            if draw_pill_btn(
                d2d,
                hits,
                "phone_arrived_view",
                view_r,
                tr(is_id, "View", "Lihat"),
                true,
                Some(emerald),
                input,
            ) {
                state.phone_open = false;
                state.scroll.target = 0.0;
            }
        } else if snap.connected.len() == 1 {
            d2d.draw_text(
                tr(
                    is_id,
                    "Files sent from your phone appear directly in the Files tab.",
                    "File yang dikirim dari HP langsung masuk ke tab Files.",
                ),
                Rect::new(rx, cy + 4.0, rw, 16.0),
                &TextStyle::default().size(10.0).color(Color::white(0.48)).ellipsis(),
            );
        }
    } else {
        let steps = if is_id {
            [
                "1. Pastikan HP & laptop di Wi-Fi atau hotspot sama",
                "2. Scan QR di kiri dengan kamera HP",
                "3. Klik Izinkan di SelaBar sesuai kode di layar HP",
            ]
        } else {
            [
                "1. Connect phone to same Wi-Fi or laptop hotspot",
                "2. Scan QR on the left with your phone camera",
                "3. Approve the 4-digit pairing prompt here",
            ]
        };
        let mut sy = body_y + 2.0;
        for step in steps {
            d2d.draw_text(
                step,
                Rect::new(rx, sy, rw, 20.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(Color::white(0.76))
                    .vcenter()
                    .ellipsis(),
            );
            sy += 23.0;
        }
    }

    // Footer: LAN URL + Windows Firewall shortcut
    let fw_w = 88.0;
    d2d.draw_text(
        &snap.url,
        Rect::new(rx, strip.bottom() - 18.0, (rw - fw_w - 6.0).max(80.0), 16.0),
        &TextStyle::default()
            .size(9.5)
            .color(Color::white(0.38))
            .vcenter()
            .ellipsis(),
    );
    let fw_r = Rect::new(strip.right() - fw_w, strip.bottom() - 19.0, fw_w, 17.0);
    let fw_h = hits.register(
        "phone_share_fw",
        fw_r,
        CursorKind::Pointer,
        Some("Buka Windows Firewall jika HP gagal membuka halaman".to_string()),
        input,
    );
    d2d.draw_text(
        tr(is_id, "Firewall...", "Cek Firewall"),
        fw_r,
        &TextStyle::default()
            .size(9.5)
            .medium()
            .color(Color::white(if fw_h.hovered { 0.85 } else { 0.45 }))
            .right()
            .vcenter(),
    );
    if fw_h.clicked {
        phone_share::open_firewall_settings();
    }
}

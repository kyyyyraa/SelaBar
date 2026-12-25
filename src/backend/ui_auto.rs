use crate::backend::system::{
    direct_click_in_window, enum_visible_windows, find_active_browser_doc_for_hwnd, make_uia_i4,
    send_unicode_text, silent, WindowEnumItem, BROWSER_STEMS,
};
use crate::backend::win;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationInvokePattern, IUIAutomationLegacyIAccessiblePattern,
    IUIAutomationScrollItemPattern, IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
    IUIAutomationValuePattern, ToggleState_On, TreeScope_Descendants, TreeScope_Subtree,
    UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
    UIA_ControlTypePropertyId, UIA_DataItemControlTypeId, UIA_EditControlTypeId,
    UIA_GroupControlTypeId, UIA_HyperlinkControlTypeId, UIA_InvokePatternId,
    UIA_LegacyIAccessiblePatternId, UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId,
    UIA_RadioButtonControlTypeId, UIA_ScrollItemPatternId, UIA_SelectionItemPatternId,
    UIA_SliderControlTypeId, UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId,
    UIA_TextControlTypeId, UIA_TogglePatternId, UIA_TreeItemControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, SetCursorPos};

#[derive(Clone, Debug)]
struct CachedRef {
    hwnd: isize,
    cx: i32,
    cy: i32,
    name: String,
    ct: i32,
    runtime_id: Vec<i32>,
    is_browser: bool,
    scroll_gen: u64,
}

unsafe fn read_runtime_id(el: &IUIAutomationElement) -> Vec<i32> {
    let Ok(psa) = el.GetRuntimeId() else {
        return Vec::new();
    };
    if psa.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let (Ok(lb), Ok(ub)) = (SafeArrayGetLBound(psa, 1), SafeArrayGetUBound(psa, 1)) {
        if ub >= lb && (ub - lb) < 64 {
            for idx in lb..=ub {
                let mut val: i32 = 0;
                if SafeArrayGetElement(psa, &idx, &mut val as *mut i32 as *mut _).is_ok() {
                    out.push(val);
                }
            }
        }
    }
    let _ = SafeArrayDestroy(psa);
    out
}

static REF_CACHE: OnceLock<Mutex<HashMap<String, CachedRef>>> = OnceLock::new();
static HAS_AGENT_DESKTOP: OnceLock<bool> = OnceLock::new();
static BROWSER_SCROLL_GEN: AtomicU64 = AtomicU64::new(0);

fn current_scroll_gen() -> u64 {
    BROWSER_SCROLL_GEN.load(Ordering::Relaxed)
}

fn bump_scroll_gen() -> u64 {
    BROWSER_SCROLL_GEN.fetch_add(1, Ordering::Relaxed) + 1
}

fn ref_cache() -> &'static Mutex<HashMap<String, CachedRef>> {
    REF_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn has_agent_desktop_cli() -> bool {
    *HAS_AGENT_DESKTOP.get_or_init(|| {
        let mut cmd = Command::new("agent-desktop");
        cmd.arg("--version");
        silent(&mut cmd)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    })
}

fn store_refs(prefix: &str, entries: Vec<(String, CachedRef)>) {
    if let Ok(mut g) = ref_cache().lock() {
        g.retain(|k, _| !k.starts_with(prefix));
        for (k, v) in entries {
            g.insert(k, v);
        }
    }
}

fn lookup_ref(id: &str) -> Option<CachedRef> {
    let key = id.trim();
    ref_cache()
        .lock()
        .ok()
        .and_then(|g| g.get(key).cloned())
}

pub fn is_youtube_skip_ad_label(raw: &str) -> bool {
    let norm: String = raw
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if norm.is_empty() || norm.len() > 42 {
        return false;
    }
    const EXCLUDE: &[&str] = &[
        "skip navigation",
        "lewati navigasi",
        "skip to",
        "lewati ke",
        "skip forward",
        "skip backward",
        "skip intro",
        "lewati intro",
        "skip recap",
        "dalam ",
        " in ",
    ];
    if EXCLUDE.iter().any(|bad| norm.contains(bad)) {
        return false;
    }
    matches!(
        norm.as_str(),
        "lewati iklan" | "skip ad" | "skip ads" | "lewati" | "skip"
    ) || norm.contains("lewati iklan")
        || norm.contains("skip ad")
        || norm.contains("skip ads")
}

unsafe fn extract_uia_label(
    el: &IUIAutomationElement,
    ct: i32,
    text_cond: Option<&IUIAutomationCondition>,
) -> String {
    let clean = |raw: String| -> String {
        raw.split_whitespace().collect::<Vec<_>>().join(" ")
    };

    if let Ok(nm) = el.CurrentName() {
        let s = clean(nm.to_string());
        if !s.is_empty() {
            return s;
        }
    }
    if let Ok(ht) = el.CurrentHelpText() {
        let s = clean(ht.to_string());
        if !s.is_empty() {
            return s;
        }
    }
    if let Ok(acc) =
        el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
    {
        if let Ok(nm) = acc.CurrentName() {
            let s = clean(nm.to_string());
            if !s.is_empty() {
                return s;
            }
        }
        if let Ok(desc) = acc.CurrentDescription() {
            let s = clean(desc.to_string());
            if !s.is_empty() {
                return s;
            }
        }
        if let Ok(val) = acc.CurrentValue() {
            let s = clean(val.to_string());
            if !s.is_empty() && s.len() <= 120 {
                return s;
            }
        }
    }
    if ct != UIA_TextControlTypeId.0 && ct != UIA_GroupControlTypeId.0 {
        if let Some(cond) = text_cond {
            if let Ok(child_txt) = el.FindFirst(TreeScope_Subtree, cond) {
                if let Ok(nm) = child_txt.CurrentName() {
                    let s = clean(nm.to_string());
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
        }
    }
    String::new()
}

unsafe fn invoke_or_click_element(
    el: &IUIAutomationElement,
    hwnd: isize,
    cx: i32,
    cy: i32,
    prefer_direct_click: bool,
) -> bool {
    if !prefer_direct_click {
        if let Ok(sel) =
            el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
        {
            if sel.Select().is_ok() {
                return true;
            }
        }
        if let Ok(inv) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            if inv.Invoke().is_ok() {
                return true;
            }
        }
        if let Ok(acc) = el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
            UIA_LegacyIAccessiblePatternId,
        ) {
            if acc.DoDefaultAction().is_ok() {
                return true;
            }
        }
    }
    let _ = el.SetFocus();
    direct_click_in_window(hwnd, cx, cy);
    true
}

fn ensure_window_restored_and_rect(hwnd: isize) -> RECT {
    let mut wr = RECT::default();
    if hwnd == 0 {
        return wr;
    }
    unsafe {
        let h = HWND(hwnd as *mut _);
        let _ = GetWindowRect(h, &mut wr);
        let iconic = windows::Win32::UI::WindowsAndMessaging::IsIconic(h).as_bool();
        if iconic || wr.left < -10000 || (wr.right - wr.left) < 120 {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                h,
                windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
            );
            win::focus_hwnd(hwnd);
            std::thread::sleep(Duration::from_millis(260));
            let _ = GetWindowRect(h, &mut wr);
        }
    }
    wr
}

fn find_browser_window<'a>(
    windows: &'a [WindowEnumItem],
    browser_hint: Option<&str>,
    prefer_youtube: bool,
) -> Option<&'a WindowEnumItem> {
    let tok = browser_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(crate::backend::system::normalize_browser_token)
        .unwrap_or_default();
    if !tok.is_empty() {
        return windows
            .iter()
            .find(|w| w.stem == tok || w.stem.contains(&tok));
    }
    if prefer_youtube {
        if let Some(yt) = windows
            .iter()
            .find(|w| BROWSER_STEMS.contains(&w.stem.as_str()) && w.title.to_lowercase().contains("youtube"))
        {
            return Some(yt);
        }
    }
    windows
        .iter()
        .find(|w| BROWSER_STEMS.contains(&w.stem.as_str()))
}

pub(crate) fn compute_wheel_delta(dir: &str, amount: Option<i32>) -> i32 {
    let notches = amount.unwrap_or(5).clamp(1, 12);
    if dir.contains("up") || dir.contains("atas") {
        notches * 120
    } else {
        -notches * 120
    }
}

unsafe fn send_mouse_wheel_in_bounds(hwnd: isize, bounds: RECT, wheel_delta: i32) {
    let cx = (bounds.left + bounds.right) / 2;
    let cy = (bounds.top + bounds.bottom) / 2;
    let mut saved = POINT::default();
    let has_saved = GetCursorPos(&mut saved).is_ok();
    win::focus_hwnd(hwnd);
    let _ = SetCursorPos(cx, cy);
    std::thread::sleep(Duration::from_millis(18));
    let inp = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: wheel_delta as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                time: 0,
                dwExtraInfo: SELABAR_SYNTHETIC_INPUT_TAG,
            },
        },
    };
    let _ = SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
    std::thread::sleep(Duration::from_millis(24));
    if has_saved {
        let _ = SetCursorPos(saved.x, saved.y);
    }
}

unsafe fn scroll_element_into_view_and_center(
    el: &IUIAutomationElement,
    bounds: RECT,
) -> Option<(i32, i32)> {
    let mut br = el.CurrentBoundingRectangle().ok()?;
    let need_scroll = el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(false)
        || br.top < bounds.top + 28
        || br.bottom > bounds.bottom - 28;
    if need_scroll {
        if let Ok(sc) = el.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) {
            if sc.ScrollIntoView().is_ok() {
                std::thread::sleep(Duration::from_millis(75));
                if let Ok(new_br) = el.CurrentBoundingRectangle() {
                    br = new_br;
                }
            }
        }
    }
    if br.right <= bounds.left || br.left >= bounds.right || br.bottom <= bounds.top || br.top >= bounds.bottom {
        return None;
    }
    let cx = ((br.left + br.right) / 2).clamp(bounds.left + 2, bounds.right - 2);
    let cy = ((br.top + br.bottom) / 2).clamp(bounds.top + 2, bounds.bottom - 2);
    Some((cx, cy))
}

unsafe fn build_or_control_type_condition(
    uia: &IUIAutomation,
    types: &[(i32, &str)],
) -> Option<IUIAutomationCondition> {
    let mut acc: Option<IUIAutomationCondition> = None;
    for &(ct, _) in types {
        let v = make_uia_i4(ct);
        let cond = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v).ok()?;
        acc = Some(match acc {
            None => cond,
            Some(prev) => uia.CreateOrCondition(&prev, &cond).ok()?,
        });
    }
    acc
}

struct CollectedUiItem {
    ct: i32,
    role: String,
    name: String,
    state_tag: String,
    cx: i32,
    cy: i32,
    runtime_id: Vec<i32>,
    el: IUIAutomationElement,
}

fn format_interactive_tag(name: &str, state_tag: &str) -> String {
    if state_tag.is_empty() {
        format!("\"{}\"", name)
    } else {
        format!("\"{}\" {}", name, state_tag)
    }
}

fn read_state_and_value(el: &IUIAutomationElement, ct: i32) -> String {
    unsafe {
        if matches!(
            ct,
            x if x == UIA_RadioButtonControlTypeId.0
                || x == UIA_CheckBoxControlTypeId.0
                || x == UIA_ListItemControlTypeId.0
                || x == UIA_TabItemControlTypeId.0
        ) {
            if let Ok(sel) =
                el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            {
                if sel.CurrentIsSelected().map(|b| b.as_bool()).unwrap_or(false) {
                    return "[checked]".to_string();
                }
            }
            if let Ok(tog) =
                el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            {
                if tog.CurrentToggleState().ok() == Some(ToggleState_On) {
                    return "[checked]".to_string();
                }
            }
        }
        if ct == UIA_EditControlTypeId.0 || ct == UIA_ComboBoxControlTypeId.0 {
            if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                if let Ok(v) = vp.CurrentValue() {
                    let clean_v: String = v
                        .to_string()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(40)
                        .collect();
                    if !clean_v.is_empty() {
                        return format!("val=\"{}\"", clean_v);
                    }
                }
            }
        }
    }
    String::new()
}

fn collect_elements_single_pass(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    bounds: RECT,
    types: &[(i32, &str)],
    include_text: bool,
    query_low: Option<&str>,
    max_interactive: usize,
    max_text: usize,
) -> (Vec<CollectedUiItem>, Vec<CollectedUiItem>) {
    let mut scan_types = types.to_vec();
    if include_text && !scan_types.iter().any(|(ct, _)| *ct == UIA_TextControlTypeId.0) {
        scan_types.push((UIA_TextControlTypeId.0, "Text"));
    }

    let role_of = |ct_id: i32| -> Option<&str> {
        scan_types.iter().find(|&&(id, _)| id == ct_id).map(|&(_, r)| r)
    };

    let mut interactive = Vec::new();
    let mut texts = Vec::new();
    let mut seen: HashSet<(i32, i32, bool, String)> = HashSet::new();

    unsafe {
        let text_cond = uia
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &make_uia_i4(UIA_TextControlTypeId.0),
            )
            .ok();

        let or_cond = build_or_control_type_condition(uia, &scan_types);
        let nodes = if let Some(cond) = or_cond {
            root.FindAll(TreeScope_Descendants, &cond).ok()
        } else {
            None
        };

        let mut handle_el = |el: IUIAutomationElement, ct: i32, role: &str| -> bool {
            let is_text = ct == UIA_TextControlTypeId.0;
            if is_text && texts.len() >= max_text * 2 {
                return interactive.len() >= max_interactive * 2
                    && (!include_text || texts.len() >= max_text * 2);
            }
            if !is_text && interactive.len() >= max_interactive * 2 {
                return interactive.len() >= max_interactive * 2
                    && (!include_text || texts.len() >= max_text * 2);
            }
            if el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(false) {
                return false;
            }
            if ct == UIA_GroupControlTypeId.0 {
                let focusable = el
                    .CurrentIsKeyboardFocusable()
                    .map(|b| b.as_bool())
                    .unwrap_or(false);
                let has_invoke = el
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .is_ok();
                let has_def = el
                    .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                        UIA_LegacyIAccessiblePatternId,
                    )
                    .ok()
                    .and_then(|a| a.CurrentDefaultAction().ok())
                    .is_some_and(|s| !s.to_string().trim().is_empty());
                if !focusable && !has_invoke && !has_def {
                    return false;
                }
            }
            let name_clean = extract_uia_label(&el, ct, text_cond.as_ref());
            if name_clean.is_empty() {
                return false;
            }
            let name_low = name_clean.to_lowercase();
            if !is_text {
                if let Some(q) = query_low {
                    if !name_low.contains(q) && !role.to_lowercase().contains(q) {
                        return false;
                    }
                }
            }
            let Ok(br) = el.CurrentBoundingRectangle() else {
                return false;
            };
            let bw = br.right - br.left;
            let bh = br.bottom - br.top;
            let vis_left = br.left.max(bounds.left);
            let vis_right = br.right.min(bounds.right);
            let vis_top = br.top.max(bounds.top);
            let vis_bottom = br.bottom.min(bounds.bottom);
            let vis_w = vis_right - vis_left;
            let vis_h = vis_bottom - vis_top;
            if bw < 6 || bh < 6 || vis_w < 6 || vis_h < (if is_text { 6 } else { 10 }) {
                return false;
            }
            let cx = ((vis_left + vis_right) / 2).clamp(bounds.left + 2, bounds.right - 2);
            let cy = ((vis_top + vis_bottom) / 2).clamp(bounds.top + 2, bounds.bottom - 2);
            let key = (cx / 4, cy / 4, is_text, name_low);
            if seen.insert(key) {
                let short_name: String = name_clean.chars().take(160).collect();
                let state_tag = if is_text {
                    String::new()
                } else {
                    read_state_and_value(&el, ct)
                };
                let runtime_id = if is_text {
                    Vec::new()
                } else {
                    read_runtime_id(&el)
                };
                let item = CollectedUiItem {
                    ct,
                    role: role.to_string(),
                    name: short_name,
                    state_tag,
                    cx,
                    cy,
                    runtime_id,
                    el,
                };
                if is_text {
                    texts.push(item);
                } else {
                    interactive.push(item);
                }
            }
            interactive.len() >= max_interactive * 2
                && (!include_text || texts.len() >= max_text * 2)
        };

        if let Some(arr) = nodes {
            let count = arr.Length().unwrap_or(0).min(1600);
            for i in 0..count {
                let Ok(el) = arr.GetElement(i) else { continue };
                let Ok(ct_id) = el.CurrentControlType() else { continue };
                if let Some(role) = role_of(ct_id.0) {
                    if handle_el(el, ct_id.0, role) {
                        break;
                    }
                }
            }
        } else {
            for &(ct, role) in &scan_types {
                let v = make_uia_i4(ct);
                let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v) else {
                    continue;
                };
                let Ok(arr) = root.FindAll(TreeScope_Descendants, &cond) else {
                    continue;
                };
                let max_scan = if ct == UIA_GroupControlTypeId.0 { 120 } else { 450 };
                let count = arr.Length().unwrap_or(0).min(max_scan);
                for i in 0..count {
                    let Ok(el) = arr.GetElement(i) else { continue };
                    let _ = handle_el(el, ct, role);
                }
            }
        }
    }

    // Drop redundant clickable Group wrappers that sit on the same row as a concrete form control.
    let concrete_rows: Vec<(i32, String)> = interactive
        .iter()
        .filter(|it| matches!(it.role.as_str(), "Radio" | "CheckBox" | "Edit" | "ComboBox" | "Button"))
        .map(|it| (it.cy, it.name.to_lowercase()))
        .collect();
    interactive.retain(|it| {
        if it.role != "Group" {
            return true;
        }
        let low = it.name.to_lowercase();
        !concrete_rows
            .iter()
            .any(|(cy, nm)| (*cy - it.cy).abs() <= 14 && (*nm == low || low.contains(nm.as_str())))
    });

    interactive.sort_by_key(|it| (it.cy / 8, it.cx));
    interactive.truncate(max_interactive);
    texts.sort_by_key(|it| (it.cy / 8, it.cx));
    texts.truncate(max_text * 2);

    // Filter out Text nodes that duplicate an interactive label on the exact same visual row.
    let mut clean_texts = Vec::with_capacity(max_text);
    for t in texts {
        let t_low = t.name.to_lowercase();
        let dup_interactive = interactive.iter().any(|it| {
            (it.cy - t.cy).abs() <= 16 && it.name.to_lowercase() == t_low
        });
        if !dup_interactive {
            clean_texts.push(t);
            if clean_texts.len() >= max_text {
                break;
            }
        }
    }

    (interactive, clean_texts)
}

fn collect_elements_in_root(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    bounds: RECT,
    types: &[(i32, &str)],
    query_low: Option<&str>,
    limit: usize,
) -> Vec<(String, String, i32, i32, IUIAutomationElement)> {
    let (interactive, _) =
        collect_elements_single_pass(uia, root, bounds, types, false, query_low, limit, 0);
    interactive
        .into_iter()
        .map(|it| (it.role, it.name, it.cx, it.cy, it.el))
        .collect()
}

fn browser_snapshot_blocking(
    query: Option<&str>,
    browser: Option<&str>,
    include_text: bool,
) -> Result<String, String> {
    let windows = unsafe { enum_visible_windows() };
    let Some(bw) = find_browser_window(&windows, browser, false) else {
        return Err(if browser.map(str::trim).unwrap_or("").is_empty() {
            "Tidak ada jendela browser yang terbuka.".to_string()
        } else {
            format!(
                "Jendela browser '{}' tidak ditemukan terbuka.",
                browser.unwrap_or_default().trim()
            )
        });
    };
    let hwnd = bw.hwnd;
    let stem = bw.stem.clone();
    let title = bw.title.clone();
    let q_low = query
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    std::thread::spawn(move || unsafe {
        let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let res = (|| -> Result<String, String> {
            let uia = CoCreateInstance::<_, IUIAutomation>(
                &CUIAutomation,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|e| format!("UIA init gagal: {:?}", e))?;

            let mut wr = ensure_window_restored_and_rect(hwnd);
            let is_gecko = matches!(stem.as_str(), "zen" | "zenbrowser" | "firefox");

            let mut root = uia
                .ElementFromHandle(HWND(hwnd as *mut _))
                .map_err(|_| "Gagal membaca elemen browser.".to_string())?;
            let mut doc_opt = find_active_browser_doc_for_hwnd(&uia, &root, hwnd, wr, None);
            if doc_opt.is_none() {
                // Wake lazy Gecko/Chromium UIA tree once if no document was exposed yet.
                win::focus_hwnd(hwnd);
                std::thread::sleep(Duration::from_millis(200));
                let _ = GetWindowRect(HWND(hwnd as *mut _), &mut wr);
                if let Ok(r2) = uia.ElementFromHandle(HWND(hwnd as *mut _)) {
                    root = r2;
                    doc_opt = find_active_browser_doc_for_hwnd(&uia, &root, hwnd, wr, None);
                }
            }

            let types = [
                (UIA_ButtonControlTypeId.0, "Button"),
                (UIA_HyperlinkControlTypeId.0, "Link"),
                (UIA_EditControlTypeId.0, "Edit"),
                (UIA_ListItemControlTypeId.0, "ListItem"),
                (UIA_DataItemControlTypeId.0, "DataItem"),
                (UIA_CheckBoxControlTypeId.0, "CheckBox"),
                (UIA_ComboBoxControlTypeId.0, "ComboBox"),
                (UIA_MenuItemControlTypeId.0, "MenuItem"),
                (UIA_TabItemControlTypeId.0, "Tab"),
                (UIA_SliderControlTypeId.0, "Slider"),
                (UIA_RadioButtonControlTypeId.0, "Radio"),
                (UIA_GroupControlTypeId.0, "Group"),
            ];

            let (mut search_root, mut bounds) = match &doc_opt {
                Some((d, r)) => (d.clone(), *r),
                None => (
                    root.clone(),
                    RECT {
                        left: wr.left + 44,
                        top: wr.top + 44,
                        right: wr.right,
                        bottom: wr.bottom,
                    },
                ),
            };

            let (mut items, mut text_nodes) = collect_elements_single_pass(
                &uia,
                &search_root,
                bounds,
                &types,
                include_text,
                q_low.as_deref(),
                100,
                90,
            );
            if is_gecko && items.is_empty() {
                win::focus_hwnd(hwnd);
                std::thread::sleep(Duration::from_millis(160));
                let _ = GetWindowRect(HWND(hwnd as *mut _), &mut wr);
                if let Ok(r2) = uia.ElementFromHandle(HWND(hwnd as *mut _)) {
                    root = r2;
                    doc_opt = find_active_browser_doc_for_hwnd(&uia, &root, hwnd, wr, None);
                    let content_fb = RECT {
                        left: wr.left + 44,
                        top: wr.top + 44,
                        right: wr.right,
                        bottom: wr.bottom,
                    };
                    let (sr, rb) = match &doc_opt {
                        Some((d, r)) => (d.clone(), *r),
                        None => (root.clone(), content_fb),
                    };
                    search_root = sr;
                    bounds = rb;
                    let pair = collect_elements_single_pass(
                        &uia,
                        &search_root,
                        bounds,
                        &types,
                        include_text,
                        q_low.as_deref(),
                        100,
                        90,
                    );
                    items = pair.0;
                    text_nodes = pair.1;
                }
            }
            if items.is_empty() && doc_opt.is_some() {
                let content_fb = RECT {
                    left: wr.left + 44,
                    top: wr.top + 44,
                    right: wr.right,
                    bottom: wr.bottom,
                };
                let pair = collect_elements_single_pass(
                    &uia,
                    &root,
                    content_fb,
                    &types,
                    include_text,
                    q_low.as_deref(),
                    100,
                    90,
                );
                items = pair.0;
                text_nodes = pair.1;
            }

            if items.is_empty() && text_nodes.is_empty() {
                return Ok(format!(
                    "Browser ({}): {}\nTidak ada elemen interaktif UIA yang cocok terlihat.",
                    stem, title
                ));
            }

            let gen = current_scroll_gen();
            let mut cache_entries = Vec::with_capacity(items.len());
            enum LineKind {
                Interactive {
                    ref_id: String,
                    role: String,
                    name: String,
                    state_tag: String,
                    cx: i32,
                    cy: i32,
                },
                Text {
                    name: String,
                    cx: i32,
                    cy: i32,
                },
            }

            let mut merged: Vec<LineKind> = Vec::with_capacity(items.len() + text_nodes.len());
            for (i, it) in items.into_iter().enumerate() {
                let ref_id = format!("@b{}", i + 1);
                cache_entries.push((
                    ref_id.clone(),
                    CachedRef {
                        hwnd,
                        cx: it.cx,
                        cy: it.cy,
                        name: it.name.clone(),
                        ct: it.ct,
                        runtime_id: it.runtime_id,
                        is_browser: true,
                        scroll_gen: gen,
                    },
                ));
                merged.push(LineKind::Interactive {
                    ref_id,
                    role: it.role,
                    name: it.name,
                    state_tag: it.state_tag,
                    cx: it.cx,
                    cy: it.cy,
                });
            }
            for t in text_nodes {
                merged.push(LineKind::Text {
                    name: t.name,
                    cx: t.cx,
                    cy: t.cy,
                });
            }
            // Interleave Text + @bN strictly top-to-bottom, left-to-right so prompts sit right above their inputs.
            merged.sort_by_key(|entry| match entry {
                LineKind::Text { cy, cx, .. } => (cy / 8, *cx, 0u8),
                LineKind::Interactive { cy, cx, .. } => (cy / 8, *cx, 1u8),
            });

            store_refs("@b", cache_entries);
            let mut lines = Vec::with_capacity(merged.len() + 2);
            lines.push(format!("Browser ({}): {}", stem, title));
            for entry in merged {
                match entry {
                    LineKind::Interactive {
                        ref_id,
                        role,
                        name,
                        state_tag,
                        cx,
                        cy,
                    } => {
                        let lbl = format_interactive_tag(&name, &state_tag);
                        lines.push(format!("{} [{}] {} ({},{})", ref_id, role, lbl, cx, cy));
                    }
                    LineKind::Text { name, .. } => {
                        lines.push(name);
                    }
                }
            }
            Ok(lines.join("\n"))
        })();

        if init_ok {
            CoUninitialize();
        }
        res
    })
    .join()
    .unwrap_or_else(|_| Err("Worker UIA browser terhenti.".to_string()))
}

pub async fn browser_snapshot(
    query: Option<String>,
    browser: Option<String>,
    include_text: bool,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        browser_snapshot_blocking(query.as_deref(), browser.as_deref(), include_text)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn find_best_target_in_root(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    bounds: RECT,
    types: &[(i32, &str)],
    target_low: &str,
) -> Option<(u8, bool, String, i32, i32, IUIAutomationElement)> {
    let items = collect_elements_in_root(uia, root, bounds, types, None, 200);
    let mut best: Option<(u8, bool, String, i32, i32, IUIAutomationElement)> = None;
    for (role, name, cx, cy, el) in items {
        let low = name.to_lowercase();
        let tier = if low == target_low {
            3
        } else if low.starts_with(target_low) {
            2
        } else if low.contains(target_low) {
            1
        } else {
            0
        };
        if tier == 0 {
            continue;
        }
        let is_text = role == "Text";
        let better = match &best {
            None => true,
            Some((bt, bt_text, _, _, _, _)) => (tier > *bt) || (tier == *bt && *bt_text && !is_text),
        };
        if better {
            best = Some((tier, is_text, name, cx, cy, el));
            if tier == 3 && !is_text {
                break;
            }
        }
    }
    best
}

fn browser_viewport_bounds(hwnd: isize) -> RECT {
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(HWND(hwnd as *mut _), &mut wr);
    }
    RECT {
        left: wr.left + 44,
        top: wr.top + 88,
        right: (wr.right - 20).max(wr.left + 120),
        bottom: (wr.bottom - 20).max(wr.top + 140),
    }
}

fn perform_browser_scroll_blocking(hwnd: isize, dir: &str, amount: Option<i32>) -> Result<String, String> {
    let d = dir.trim().to_lowercase();
    let _ = ensure_window_restored_and_rect(hwnd);
    win::focus_hwnd(hwnd);
    std::thread::sleep(Duration::from_millis(45));
    bump_scroll_gen();

    if d.contains("top") || d.contains("awal") {
        win::send_keys("ctrl+home")?;
        return Ok("Halaman digulir ke paling atas.".to_string());
    }
    if d.contains("bottom") || d.contains("bawah_akhir") || d == "end" {
        win::send_keys("ctrl+end")?;
        return Ok("Halaman digulir ke paling bawah.".to_string());
    }
    let bounds = browser_viewport_bounds(hwnd);
    let delta = compute_wheel_delta(&d, amount);
    unsafe {
        send_mouse_wheel_in_bounds(hwnd, bounds, delta);
    }
    Ok(format!(
        "Halaman digulir {} ({} langkah).",
        if delta > 0 { "ke atas" } else { "ke bawah" },
        amount.unwrap_or(5).clamp(1, 12)
    ))
}

unsafe fn perform_type_after_focus(txt: &str, clear: bool, enter_after: bool) {
    if clear {
        let _ = win::send_keys("ctrl+a");
        std::thread::sleep(Duration::from_millis(20));
        let _ = win::send_keys("backspace");
        std::thread::sleep(Duration::from_millis(25));
    }
    if !txt.is_empty() {
        std::thread::sleep(Duration::from_millis(45));
        send_unicode_text(txt);
    }
    if enter_after {
        std::thread::sleep(Duration::from_millis(40));
        let _ = win::send_keys("enter");
    }
}

fn append_snapshot_if_requested(
    mut msg: String,
    browser: Option<&str>,
    snapshot_after: bool,
    scrolled: bool,
) -> Result<String, String> {
    if !snapshot_after {
        return Ok(msg);
    }
    std::thread::sleep(Duration::from_millis(if scrolled { 150 } else { 80 }));
    if let Ok(snap) = browser_snapshot_blocking(None, browser, true) {
        msg.push_str("\n\n--- Snapshot Terbaru ---\n");
        msg.push_str(&snap);
    }
    Ok(msg)
}

unsafe fn element_matches_ref(el: &IUIAutomationElement, cref: &CachedRef) -> bool {
    if !cref.runtime_id.is_empty() {
        let rid = read_runtime_id(el);
        if !rid.is_empty() && rid == cref.runtime_id {
            return true;
        }
    }
    if cref.ct != 0 {
        if let Ok(ct) = el.CurrentControlType() {
            if ct.0 == cref.ct {
                if let Ok(nm) = el.CurrentName() {
                    let s = nm.to_string();
                    if !s.is_empty() && s.eq_ignore_ascii_case(&cref.name) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Verifies whether `(cref.cx, cref.cy)` still hits the exact cached UIA control.
/// If a prior click/focus shifted the page (common in Google Forms/quizzes), locates
/// the exact control by `RuntimeId` (or nearest matching `(ct, name)`), scrolls it cleanly
/// into view, and returns its live center coordinates + element handle.
unsafe fn resolve_live_browser_ref(
    uia: &IUIAutomation,
    search_root: &IUIAutomationElement,
    bounds: RECT,
    cref: &CachedRef,
) -> (i32, i32, Option<IUIAutomationElement>) {
    // 1. Fast path (< 2ms): check ElementFromPoint + parent walker for exact match
    if let Ok(hit) = uia.ElementFromPoint(POINT { x: cref.cx, y: cref.cy }) {
        if element_matches_ref(&hit, cref) {
            return (cref.cx, cref.cy, Some(hit));
        }
        if let Ok(walker) = uia.ControlViewWalker() {
            let mut cur = hit;
            for _ in 0..3 {
                let Ok(parent) = walker.GetParentElement(&cur) else {
                    break;
                };
                if element_matches_ref(&parent, cref) {
                    return (cref.cx, cref.cy, Some(parent));
                }
                cur = parent;
            }
        }
    }

    // 2. Shift-recovery path: find exact RuntimeId (or nearest exact name with same ControlType)
    if cref.ct != 0 {
        let v = make_uia_i4(cref.ct);
        if let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v) {
            if let Ok(arr) = search_root.FindAll(TreeScope_Descendants, &cond) {
                let count = arr.Length().unwrap_or(0).min(600);
                let mut best_name_match: Option<(i32, IUIAutomationElement)> = None;
                let text_cond = uia
                    .CreatePropertyCondition(
                        UIA_ControlTypePropertyId,
                        &make_uia_i4(UIA_TextControlTypeId.0),
                    )
                    .ok();
                for i in 0..count {
                    let Ok(el) = arr.GetElement(i) else { continue };
                    if !cref.runtime_id.is_empty() {
                        let rid = read_runtime_id(&el);
                        if !rid.is_empty() && rid == cref.runtime_id {
                            if let Some((fx, fy)) = scroll_element_into_view_and_center(&el, bounds) {
                                return (fx, fy, Some(el));
                            }
                            return (cref.cx, cref.cy, Some(el));
                        }
                    }
                    let nm = extract_uia_label(&el, cref.ct, text_cond.as_ref());
                    if !nm.is_empty() && nm.eq_ignore_ascii_case(&cref.name) {
                        if let Ok(br) = el.CurrentBoundingRectangle() {
                            let cy = (br.top + br.bottom) / 2;
                            let dist = (cy - cref.cy).abs();
                            if best_name_match.as_ref().map_or(true, |(d, _)| dist < *d) {
                                best_name_match = Some((dist, el));
                            }
                        }
                    }
                }
                if let Some((_, el)) = best_name_match {
                    if let Some((fx, fy)) = scroll_element_into_view_and_center(&el, bounds) {
                        return (fx, fy, Some(el));
                    }
                    return (cref.cx, cref.cy, Some(el));
                }
            }
        }
    }

    (cref.cx, cref.cy, None)
}

unsafe fn execute_verified_browser_ref(
    uia: &IUIAutomation,
    search_root: &IUIAutomationElement,
    bounds: RECT,
    cref: &CachedRef,
    is_type: bool,
    txt: &str,
    clear: bool,
    enter_after: bool,
) -> String {
    let (fx, fy, el_opt) = resolve_live_browser_ref(uia, search_root, bounds, cref);
    if is_type {
        if let Some(ref el) = el_opt {
            let _ = el.SetFocus();
        }
        direct_click_in_window(cref.hwnd, fx, fy);
        perform_type_after_focus(txt, clear, enter_after);
        return format!("Isi \"{}\"", cref.name);
    }

    let is_selectable = matches!(
        cref.ct,
        x if x == UIA_RadioButtonControlTypeId.0 || x == UIA_CheckBoxControlTypeId.0
    );

    direct_click_in_window(cref.hwnd, fx, fy);
    std::thread::sleep(Duration::from_millis(if is_selectable { 55 } else { 35 }));

    if is_selectable {
        if let Some(ref el) = el_opt {
            let mut st = read_state_and_value(el, cref.ct);
            if st != "[checked]" {
                // Retry via native UIA SelectionItem / Toggle pattern if browser absorbed the focus click
                let mut retried = false;
                if cref.ct == UIA_RadioButtonControlTypeId.0 {
                    if let Ok(sel) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                        UIA_SelectionItemPatternId,
                    ) {
                        if sel.Select().is_ok() {
                            retried = true;
                        }
                    }
                } else if let Ok(tog) =
                    el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                {
                    if tog.Toggle().is_ok() {
                        retried = true;
                    }
                }
                if retried {
                    std::thread::sleep(Duration::from_millis(45));
                    st = read_state_and_value(el, cref.ct);
                }
            }
            if !st.is_empty() {
                return format!("Klik \"{}\" {}", cref.name, st);
            }
        }
    }

    format!("Klik \"{}\"", cref.name)
}

#[allow(clippy::too_many_arguments)]
pub async fn browser_act(
    action: String,
    browser: Option<String>,
    target: Option<String>,
    text: Option<String>,
    key: Option<String>,
    actions: Option<Vec<Value>>,
    amount: Option<i32>,
    clear: Option<bool>,
    snapshot_after: Option<bool>,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let act = action.trim().to_lowercase();
        let snap_after = snapshot_after.unwrap_or(false);
        let clear_first = clear.unwrap_or(false);
        let windows = unsafe { enum_visible_windows() };

        if act == "batch" {
            let Some(steps) = actions.filter(|a| !a.is_empty()) else {
                return Err("parameter `actions` kosong untuk action=batch".to_string());
            };
            let Some(bw) = find_browser_window(&windows, browser.as_deref(), false) else {
                return Err("Tidak ada jendela browser yang terbuka.".to_string());
            };
            let hwnd = bw.hwnd;

            let summary_res = std::thread::spawn(move || unsafe {
                let mut wr = ensure_window_restored_and_rect(hwnd);
                win::focus_hwnd(hwnd);
                std::thread::sleep(Duration::from_millis(55));
                let _ = GetWindowRect(HWND(hwnd as *mut _), &mut wr);

                let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                let res = (|| -> Result<(String, bool), String> {
                    let uia_opt = CoCreateInstance::<_, IUIAutomation>(
                        &CUIAutomation,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )
                    .ok();
                    let doc_ctx = uia_opt.as_ref().and_then(|uia| {
                        let root = uia.ElementFromHandle(HWND(hwnd as *mut _)).ok()?;
                        let (sr, rb) = match find_active_browser_doc_for_hwnd(uia, &root, hwnd, wr, None) {
                            Some((d, r)) => (d, r),
                            None => (
                                root,
                                RECT {
                                    left: wr.left + 44,
                                    top: wr.top + 44,
                                    right: wr.right,
                                    bottom: wr.bottom,
                                },
                            ),
                        };
                        Some((sr, rb))
                    });

                    let mut results: Vec<String> = Vec::new();
                    let mut batch_scrolled = false;
                    let expected_gen = current_scroll_gen();

                    for (i, item) in steps.into_iter().take(15).enumerate() {
                        let sub_act = item
                            .get("action")
                            .and_then(|v| v.as_str())
                            .unwrap_or("click")
                            .trim()
                            .to_lowercase();
                        let sub_tgt = item
                            .get("target")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let sub_txt = item
                            .get("text")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let sub_key = item
                            .get("key")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let sub_clear = item.get("clear").and_then(|v| v.as_bool()).unwrap_or(false);
                        let sub_amount = item
                            .get("amount")
                            .and_then(|v| v.as_i64())
                            .map(|n| n as i32);

                        match sub_act.as_str() {
                            "scroll" => {
                                let dir = sub_tgt
                                    .as_deref()
                                    .or(sub_key.as_deref())
                                    .unwrap_or("down");
                                match perform_browser_scroll_blocking(hwnd, dir, sub_amount) {
                                    Ok(m) => {
                                        batch_scrolled = true;
                                        results.push(format!("{}. {}", i + 1, m));
                                    }
                                    Err(e) => {
                                        results.push(format!("{}. Gagal scroll: {}", i + 1, e));
                                        break;
                                    }
                                }
                            }
                            "key" => {
                                if let Some(k) = sub_key.as_deref().or(sub_tgt.as_deref()) {
                                    let _ = win::send_keys(k);
                                    std::thread::sleep(Duration::from_millis(35));
                                    results.push(format!("{}. Tombol {}", i + 1, k));
                                }
                            }
                            "click" | "type" => {
                                let Some(ref tid) = sub_tgt else {
                                    results.push(format!("{}. Dilewati (target kosong)", i + 1));
                                    continue;
                                };
                                if tid.starts_with("@b") {
                                    if batch_scrolled {
                                        results.push(format!(
                                            "{}. Berhenti: {} tidak bisa dipakai setelah scroll dalam satu batch (ambil snapshot baru).",
                                            i + 1, tid
                                        ));
                                        break;
                                    }
                                    let Some(cref) = lookup_ref(tid) else {
                                        results.push(format!("{}. Ref {} tidak ditemukan.", i + 1, tid));
                                        continue;
                                    };
                                    if !cref.is_browser || cref.scroll_gen != expected_gen {
                                        results.push(format!(
                                            "{}. Ref {} usang karena halaman sudah di-scroll.",
                                            i + 1, tid
                                        ));
                                        break;
                                    }
                                    let enter_after = sub_key
                                        .as_deref()
                                        .is_some_and(|k| k.eq_ignore_ascii_case("enter"));
                                    let note = if let (Some(uia), Some((sr, rb))) = (uia_opt.as_ref(), doc_ctx.as_ref()) {
                                        execute_verified_browser_ref(
                                            uia,
                                            sr,
                                            *rb,
                                            &cref,
                                            sub_act == "type",
                                            &sub_txt,
                                            sub_clear,
                                            enter_after,
                                        )
                                    } else {
                                        direct_click_in_window(cref.hwnd, cref.cx, cref.cy);
                                        if sub_act == "type" {
                                            perform_type_after_focus(&sub_txt, sub_clear, enter_after);
                                            format!("Isi \"{}\"", cref.name)
                                        } else {
                                            std::thread::sleep(Duration::from_millis(35));
                                            format!("Klik \"{}\"", cref.name)
                                        }
                                    };
                                    results.push(format!("{}. {}", i + 1, note));
                                } else {
                                    results.push(format!(
                                        "{}. Target '{}' harus memakai ref @bN di dalam batch.",
                                        i + 1, tid
                                    ));
                                }
                            }
                            other => {
                                results.push(format!("{}. Aksi '{}' tidak didukung di batch.", i + 1, other));
                            }
                        }
                    }

                    let summary = if results.is_empty() {
                        "Batch selesai tanpa aksi.".to_string()
                    } else {
                        results.join("\n")
                    };
                    Ok((summary, batch_scrolled))
                })();

                if init_ok {
                    CoUninitialize();
                }
                res
            })
            .join()
            .unwrap_or_else(|_| Err("Worker batch browser terhenti.".to_string()))?;

            return append_snapshot_if_requested(
                summary_res.0,
                browser.as_deref(),
                snap_after,
                summary_res.1,
            );
        }

        if act == "skip_ad" {
            let Some(bw) = find_browser_window(&windows, browser.as_deref(), true) else {
                return Err("Tidak ada jendela browser yang terbuka.".to_string());
            };
            let hwnd = bw.hwnd;
            return std::thread::spawn(move || unsafe {
                let mut wr = ensure_window_restored_and_rect(hwnd);
                win::focus_hwnd(hwnd);
                std::thread::sleep(Duration::from_millis(70));
                let _ = GetWindowRect(HWND(hwnd as *mut _), &mut wr);
                let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                let res = (|| -> Result<String, String> {
                    let uia = CoCreateInstance::<_, IUIAutomation>(
                        &CUIAutomation,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )
                    .map_err(|e| format!("UIA init gagal: {:?}", e))?;
                    let Ok(root) = uia.ElementFromHandle(HWND(hwnd as *mut _)) else {
                        return Err("Gagal membaca jendela browser.".to_string());
                    };
                    let (search_root, bounds) =
                        match find_active_browser_doc_for_hwnd(&uia, &root, hwnd, wr, Some("youtube")) {
                            Some((d, r)) => (d, r),
                            None => (root, wr),
                        };
                    let text_cond = uia
                        .CreatePropertyCondition(
                            UIA_ControlTypePropertyId,
                            &make_uia_i4(UIA_TextControlTypeId.0),
                        )
                        .ok();

                    for ct in [
                        UIA_ButtonControlTypeId.0,
                        UIA_HyperlinkControlTypeId.0,
                        UIA_GroupControlTypeId.0,
                        UIA_TextControlTypeId.0,
                    ] {
                        let v = make_uia_i4(ct);
                        let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v) else {
                            continue;
                        };
                        let Ok(nodes) = search_root.FindAll(TreeScope_Descendants, &cond) else {
                            continue;
                        };
                        let count = nodes.Length().unwrap_or(0).min(450);
                        for i in 0..count {
                            let Ok(el) = nodes.GetElement(i) else {
                                continue;
                            };
                            if el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(false) {
                                continue;
                            }
                            let nm = extract_uia_label(&el, ct, text_cond.as_ref());
                            if !is_youtube_skip_ad_label(&nm) {
                                continue;
                            }
                            let Ok(br) = el.CurrentBoundingRectangle() else {
                                continue;
                            };
                            if (br.right - br.left) < 12
                                || (br.bottom - br.top) < 12
                                || br.right <= bounds.left
                                || br.left >= bounds.right
                                || br.bottom <= bounds.top
                                || br.top >= bounds.bottom
                            {
                                continue;
                            }
                            let cx = (br.left + br.right) / 2;
                            let cy = (br.top + br.bottom) / 2;
                            if invoke_or_click_element(&el, hwnd, cx, cy, true) {
                                return Ok("Iklan YouTube dilewati.".to_string());
                            }
                        }
                    }
                    Ok("Tombol lewati iklan belum muncul atau tidak ada iklan aktif.".to_string())
                })();
                if init_ok {
                    CoUninitialize();
                }
                res
            })
            .join()
            .unwrap_or_else(|_| Err("Worker skip iklan terhenti.".to_string()));
        }

        if act == "navigate" {
            let raw_url = text
                .as_deref()
                .or(target.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "parameter URL kosong untuk navigate".to_string())?;
            let nav_url = if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
                raw_url.to_string()
            } else {
                format!("https://{}", raw_url)
            };
            let Some(bw) = find_browser_window(&windows, browser.as_deref(), false) else {
                return Err("Tidak ada jendela browser yang terbuka.".to_string());
            };
            let _ = ensure_window_restored_and_rect(bw.hwnd);
            if crate::backend::system::navigate_tab_to_url_blocking(bw.hwnd, &nav_url) {
                bump_scroll_gen();
                let msg = format!("Navigasi tab ke {} di {}.", nav_url, bw.stem);
                return append_snapshot_if_requested(msg, browser.as_deref(), snap_after, true);
            }
            return Err("Gagal menavigasi tab browser.".to_string());
        }

        if act == "key" {
            let k = key
                .as_deref()
                .or(target.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "parameter key kosong".to_string())?
                .to_string();
            let Some(bw) = find_browser_window(&windows, browser.as_deref(), false) else {
                return Err("Tidak ada jendela browser yang terbuka.".to_string());
            };
            let _ = ensure_window_restored_and_rect(bw.hwnd);
            win::focus_hwnd(bw.hwnd);
            std::thread::sleep(Duration::from_millis(50));
            win::send_keys(&k)?;
            return append_snapshot_if_requested(
                format!("Tombol {} dikirim ke browser.", k),
                browser.as_deref(),
                snap_after,
                false,
            );
        }

        if act == "scroll" {
            let dir = target
                .as_deref()
                .or(key.as_deref())
                .unwrap_or("down")
                .trim()
                .to_lowercase();
            let Some(bw) = find_browser_window(&windows, browser.as_deref(), false) else {
                return Err("Tidak ada jendela browser yang terbuka.".to_string());
            };
            let msg = perform_browser_scroll_blocking(bw.hwnd, &dir, amount)?;
            return append_snapshot_if_requested(msg, browser.as_deref(), snap_after, true);
        }

        // click or type
        let tgt = target
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if act == "click" && tgt.is_none() {
            return Err("target elemen click kosong".to_string());
        }

        if let Some(ref tid) = tgt {
            if tid.starts_with("@b") {
                if let Some(cref) = lookup_ref(tid) {
                    if cref.is_browser {
                        if cref.scroll_gen != current_scroll_gen() {
                            return Err(format!(
                                "Ref '{}' sudah usang karena halaman di-scroll. Panggil browser_snapshot(include_text=true) lagi untuk mendapat @bN terbaru.",
                                tid
                            ));
                        }
                        let is_type = act == "type";
                        let txt_owned = text.clone().unwrap_or_default();
                        let enter_after = key
                            .as_deref()
                            .map(|k| k.eq_ignore_ascii_case("enter"))
                            .unwrap_or(false);
                        let cref_c = cref.clone();
                        let msg = std::thread::spawn(move || unsafe {
                            let mut wr = ensure_window_restored_and_rect(cref_c.hwnd);
                            win::focus_hwnd(cref_c.hwnd);
                            std::thread::sleep(Duration::from_millis(45));
                            let _ = GetWindowRect(HWND(cref_c.hwnd as *mut _), &mut wr);
                            let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                            let out = (|| -> String {
                                if let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(
                                    &CUIAutomation,
                                    None,
                                    CLSCTX_INPROC_SERVER,
                                ) {
                                    if let Ok(root) = uia.ElementFromHandle(HWND(cref_c.hwnd as *mut _)) {
                                        let (sr, rb) = match find_active_browser_doc_for_hwnd(
                                            &uia,
                                            &root,
                                            cref_c.hwnd,
                                            wr,
                                            None,
                                        ) {
                                            Some((d, r)) => (d, r),
                                            None => (
                                                root,
                                                RECT {
                                                    left: wr.left + 44,
                                                    top: wr.top + 44,
                                                    right: wr.right,
                                                    bottom: wr.bottom,
                                                },
                                            ),
                                        };
                                        return execute_verified_browser_ref(
                                            &uia,
                                            &sr,
                                            rb,
                                            &cref_c,
                                            is_type,
                                            &txt_owned,
                                            clear_first,
                                            enter_after,
                                        );
                                    }
                                }
                                direct_click_in_window(cref_c.hwnd, cref_c.cx, cref_c.cy);
                                if is_type {
                                    perform_type_after_focus(&txt_owned, clear_first, enter_after);
                                    format!("Isi \"{}\"", cref_c.name)
                                } else {
                                    format!("Klik \"{}\"", cref_c.name)
                                }
                            })();
                            if init_ok {
                                CoUninitialize();
                            }
                            out
                        })
                        .join()
                        .unwrap_or_else(|_| format!("Klik \"{}\"", cref.name));
                        return append_snapshot_if_requested(msg, browser.as_deref(), snap_after, false);
                    }
                }
            }
        }

        let Some(bw) = find_browser_window(&windows, browser.as_deref(), false) else {
            return Err("Tidak ada jendela browser yang terbuka.".to_string());
        };
        let hwnd = bw.hwnd;
        let is_type = act == "type";
        let type_text = text.unwrap_or_default();
        let post_key = key;

        let msg = std::thread::spawn(move || unsafe {
            let mut wr = ensure_window_restored_and_rect(hwnd);
            win::focus_hwnd(hwnd);
            std::thread::sleep(Duration::from_millis(75));
            let _ = GetWindowRect(HWND(hwnd as *mut _), &mut wr);
            let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let res = (|| -> Result<String, String> {
                let uia = CoCreateInstance::<_, IUIAutomation>(
                    &CUIAutomation,
                    None,
                    CLSCTX_INPROC_SERVER,
                )
                .map_err(|e| format!("UIA init gagal: {:?}", e))?;
                let root = uia
                    .ElementFromHandle(HWND(hwnd as *mut _))
                    .map_err(|_| "Gagal membaca elemen browser.".to_string())?;
                let (search_root, bounds) = match find_active_browser_doc_for_hwnd(&uia, &root, hwnd, wr, None) {
                    Some((d, r)) => (d, r),
                    None => (
                        root.clone(),
                        RECT {
                            left: wr.left + 44,
                            top: wr.top + 44,
                            right: wr.right,
                            bottom: wr.bottom,
                        },
                    ),
                };

                if is_type && tgt.is_none() {
                    let edits = collect_elements_in_root(
                        &uia,
                        &search_root,
                        bounds,
                        &[(UIA_EditControlTypeId.0, "Edit")],
                        None,
                        5,
                    );
                    if let Some((_, name, cx, cy, el)) = edits.into_iter().next() {
                        let (fx, fy) = scroll_element_into_view_and_center(&el, bounds).unwrap_or((cx, cy));
                        let _ = el.SetFocus();
                        direct_click_in_window(hwnd, fx, fy);
                        let enter_after = post_key
                            .as_deref()
                            .map(|k| k.eq_ignore_ascii_case("enter"))
                            .unwrap_or(false);
                        perform_type_after_focus(&type_text, clear_first, enter_after);
                        return Ok(format!("Teks diketik ke \"{}\".", name));
                    }
                    return Err("Kolom input tidak ditemukan di halaman browser.".to_string());
                }

                let t_low = tgt.unwrap_or_default().to_lowercase();
                let types = if is_type {
                    vec![(UIA_EditControlTypeId.0, "Edit"), (UIA_ComboBoxControlTypeId.0, "ComboBox")]
                } else {
                    vec![
                        (UIA_ButtonControlTypeId.0, "Button"),
                        (UIA_RadioButtonControlTypeId.0, "Radio"),
                        (UIA_CheckBoxControlTypeId.0, "CheckBox"),
                        (UIA_HyperlinkControlTypeId.0, "Link"),
                        (UIA_ListItemControlTypeId.0, "ListItem"),
                        (UIA_DataItemControlTypeId.0, "DataItem"),
                        (UIA_MenuItemControlTypeId.0, "MenuItem"),
                        (UIA_TabItemControlTypeId.0, "Tab"),
                        (UIA_EditControlTypeId.0, "Edit"),
                        (UIA_GroupControlTypeId.0, "Group"),
                        (UIA_TextControlTypeId.0, "Text"),
                    ]
                };
                let hit = find_best_target_in_root(&uia, &search_root, bounds, &types, &t_low)
                    .or_else(|| {
                        let content_fb = RECT {
                            left: wr.left + 44,
                            top: wr.top + 44,
                            right: wr.right,
                            bottom: wr.bottom,
                        };
                        find_best_target_in_root(&uia, &root, content_fb, &types, &t_low)
                    });
                let Some((_, _is_text, name, cx, cy, el)) = hit else {
                    return Err(format!("Elemen browser '{}' tidak ditemukan.", t_low));
                };
                let (fx, fy) = scroll_element_into_view_and_center(&el, bounds).unwrap_or((cx, cy));
                if !invoke_or_click_element(&el, hwnd, fx, fy, true) {
                    return Err("Gagal berinteraksi dengan elemen browser.".to_string());
                }
                if is_type {
                    let enter_after = post_key
                        .as_deref()
                        .map(|k| k.eq_ignore_ascii_case("enter"))
                        .unwrap_or(false);
                    perform_type_after_focus(&type_text, clear_first, enter_after);
                    return Ok(format!("Teks diketik ke \"{}\".", name));
                }
                Ok(format!("Elemen \"{}\" diklik.", name))
            })();
            if init_ok {
                CoUninitialize();
            }
            res
        })
        .join()
        .unwrap_or_else(|_| Err("Worker aksi browser terhenti.".to_string()))?;

        append_snapshot_if_requested(msg, browser.as_deref(), snap_after, false)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn find_desktop_window<'a>(
    windows: &'a [WindowEnumItem],
    app_hint: Option<&str>,
) -> Result<&'a WindowEnumItem, String> {
    let hint_low = app_hint
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    let eligible: Vec<&WindowEnumItem> = windows
        .iter()
        .filter(|w| {
            let tl = w.title.to_lowercase();
            let sl = w.stem.as_str();
            if sl == "selabar"
                || sl == "desknotch"
                || tl == "program manager"
                || tl.contains("windows input experience")
                || sl == "textinputhost"
            {
                return false;
            }
            if hint_low.is_none() && BROWSER_STEMS.contains(&sl) {
                return false;
            }
            true
        })
        .collect();

    if let Some(ref h) = hint_low {
        if let Some(w) = eligible
            .iter()
            .find(|w| w.stem == *h || w.stem.contains(h.as_str()) || w.title.to_lowercase().contains(h.as_str()))
        {
            return Ok(*w);
        }
        let open_list: Vec<String> = eligible
            .iter()
            .take(8)
            .map(|w| format!("{} ({})", w.title, w.stem))
            .collect();
        return Err(format!(
            "Jendela aplikasi '{}' tidak ditemukan. Jendela terbuka: {}",
            h,
            if open_list.is_empty() {
                "tidak ada".to_string()
            } else {
                open_list.join(", ")
            }
        ));
    }

    eligible
        .into_iter()
        .next()
        .ok_or_else(|| "Tidak ada aplikasi desktop aktif di luar browser.".to_string())
}

pub async fn desktop_snapshot(app: Option<String>, query: Option<String>) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        if has_agent_desktop_cli() {
            if let Some(ref app_name) = app.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                let mut cmd = Command::new("agent-desktop");
                cmd.args(["snapshot", "--app", app_name, "-i"]);
                if let Ok(out) = silent(&mut cmd).output() {
                    if out.status.success() {
                        let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if !txt.is_empty() {
                            return Ok(txt);
                        }
                    }
                }
            }
        }

        let windows = unsafe { enum_visible_windows() };
        let w = find_desktop_window(&windows, app.as_deref())?;
        let hwnd = w.hwnd;
        let stem = w.stem.clone();
        let title = w.title.clone();
        let q_low = query
            .as_deref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());

        std::thread::spawn(move || unsafe {
            let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let res = (|| -> Result<String, String> {
                let uia = CoCreateInstance::<_, IUIAutomation>(
                    &CUIAutomation,
                    None,
                    CLSCTX_INPROC_SERVER,
                )
                .map_err(|e| format!("UIA init gagal: {:?}", e))?;
                let wr = ensure_window_restored_and_rect(hwnd);
                let root = uia
                    .ElementFromHandle(HWND(hwnd as *mut _))
                    .map_err(|_| "Gagal membaca UI jendela desktop.".to_string())?;

                let types = [
                    (UIA_ButtonControlTypeId.0, "Button"),
                    (UIA_MenuItemControlTypeId.0, "MenuItem"),
                    (UIA_EditControlTypeId.0, "Edit"),
                    (UIA_TabItemControlTypeId.0, "Tab"),
                    (UIA_ListItemControlTypeId.0, "ListItem"),
                    (UIA_TreeItemControlTypeId.0, "TreeItem"),
                    (UIA_DataItemControlTypeId.0, "DataItem"),
                    (UIA_CheckBoxControlTypeId.0, "CheckBox"),
                    (UIA_ComboBoxControlTypeId.0, "ComboBox"),
                    (UIA_SplitButtonControlTypeId.0, "SplitButton"),
                ];
                let items =
                    collect_elements_in_root(&uia, &root, wr, &types, q_low.as_deref(), 55);
                if items.is_empty() {
                    return Ok(format!(
                        "App ({}): {}\nTidak ada elemen UI interaktif yang terdeteksi.",
                        stem, title
                    ));
                }

                let mut cache_entries = Vec::with_capacity(items.len());
                let mut lines = Vec::with_capacity(items.len() + 1);
                lines.push(format!("App ({}): {}", stem, title));
                for (i, (role, name, cx, cy, _)) in items.into_iter().enumerate() {
                    let ref_id = format!("@d{}", i + 1);
                    lines.push(format!("{} [{}] \"{}\" ({},{})", ref_id, role, name, cx, cy));
                    cache_entries.push((
                        ref_id,
                        CachedRef {
                            hwnd,
                            cx,
                            cy,
                            name,
                            ct: 0,
                            runtime_id: Vec::new(),
                            is_browser: false,
                            scroll_gen: 0,
                        },
                    ));
                }
                store_refs("@d", cache_entries);
                Ok(lines.join("\n"))
            })();
            if init_ok {
                CoUninitialize();
            }
            res
        })
        .join()
        .unwrap_or_else(|_| Err("Worker UIA desktop terhenti.".to_string()))
    })
    .await
    .map_err(|e| e.to_string())?
}

pub async fn desktop_act(
    action: String,
    app: Option<String>,
    target: Option<String>,
    text: Option<String>,
    key: Option<String>,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let act = action.trim().to_lowercase();
        let tgt_str = target.as_deref().map(str::trim).unwrap_or("").to_string();

        if has_agent_desktop_cli() && tgt_str.starts_with("@s") {
            let mut cmd = Command::new("agent-desktop");
            match act.as_str() {
                "click" => {
                    cmd.args(["click", &tgt_str]);
                }
                "type" => {
                    let txt = text.as_deref().unwrap_or("");
                    cmd.args(["type", txt]);
                }
                "key" => {
                    let k = key.as_deref().unwrap_or(&tgt_str);
                    cmd.args(["press", k]);
                }
                _ => {}
            }
            if let Ok(out) = silent(&mut cmd).output() {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    return Ok(if s.is_empty() { "Aksi desktop selesai.".to_string() } else { s });
                }
            }
        }

        if act == "focus" {
            let windows = unsafe { enum_visible_windows() };
            let w = find_desktop_window(&windows, app.as_deref().or(target.as_deref()))?;
            let title = w.title.clone();
            let _ = ensure_window_restored_and_rect(w.hwnd);
            win::focus_hwnd(w.hwnd);
            return Ok(format!("Jendela '{}' difokuskan.", title));
        }

        if act == "key" {
            let k = key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "parameter key kosong".to_string())?
                .to_string();
            let windows = unsafe { enum_visible_windows() };
            let w = find_desktop_window(&windows, app.as_deref())?;
            let _ = ensure_window_restored_and_rect(w.hwnd);
            win::focus_hwnd(w.hwnd);
            std::thread::sleep(Duration::from_millis(60));
            win::send_keys(&k)?;
            return Ok(format!("Tombol {} dikirim ke {}.", k, w.title));
        }

        if tgt_str.starts_with("@d") {
            if let Some(cref) = lookup_ref(&tgt_str) {
                if !cref.is_browser {
                    let _ = ensure_window_restored_and_rect(cref.hwnd);
                    unsafe {
                        direct_click_in_window(cref.hwnd, cref.cx, cref.cy);
                    }
                    if act == "type" {
                        let txt = text.as_deref().unwrap_or("");
                        if !txt.is_empty() {
                            std::thread::sleep(Duration::from_millis(70));
                            unsafe {
                                send_unicode_text(txt);
                            }
                        }
                        if key.as_deref().map(|k| k.eq_ignore_ascii_case("enter")).unwrap_or(false) {
                            std::thread::sleep(Duration::from_millis(50));
                            let _ = win::send_keys("enter");
                        }
                        return Ok(format!("Teks diketik ke \"{}\".", cref.name));
                    }
                    return Ok(format!("Elemen \"{}\" diklik.", cref.name));
                }
            }
        }

        let windows = unsafe { enum_visible_windows() };
        let w = find_desktop_window(&windows, app.as_deref())?;
        let hwnd = w.hwnd;
        let is_type = act == "type";
        let type_text = text.unwrap_or_default();
        let post_key = key;

        if is_type && tgt_str.is_empty() {
            let _ = ensure_window_restored_and_rect(hwnd);
            win::focus_hwnd(hwnd);
            std::thread::sleep(Duration::from_millis(70));
            if !type_text.is_empty() {
                unsafe {
                    send_unicode_text(&type_text);
                }
            }
            if post_key.as_deref().map(|k| k.eq_ignore_ascii_case("enter")).unwrap_or(false) {
                std::thread::sleep(Duration::from_millis(50));
                let _ = win::send_keys("enter");
            }
            return Ok("Teks diketik ke aplikasi desktop.".to_string());
        }

        if tgt_str.is_empty() {
            return Err("target elemen desktop kosong".to_string());
        }

        std::thread::spawn(move || unsafe {
            win::focus_hwnd(hwnd);
            std::thread::sleep(Duration::from_millis(80));
            let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let res = (|| -> Result<String, String> {
                let uia = CoCreateInstance::<_, IUIAutomation>(
                    &CUIAutomation,
                    None,
                    CLSCTX_INPROC_SERVER,
                )
                .map_err(|e| format!("UIA init gagal: {:?}", e))?;
                let wr = ensure_window_restored_and_rect(hwnd);
                let root = uia
                    .ElementFromHandle(HWND(hwnd as *mut _))
                    .map_err(|_| "Gagal membaca UI jendela desktop.".to_string())?;
                let t_low = tgt_str.to_lowercase();
                let types = if is_type {
                    vec![
                        (UIA_EditControlTypeId.0, "Edit"),
                        (UIA_ComboBoxControlTypeId.0, "ComboBox"),
                    ]
                } else {
                    vec![
                        (UIA_ButtonControlTypeId.0, "Button"),
                        (UIA_MenuItemControlTypeId.0, "MenuItem"),
                        (UIA_TabItemControlTypeId.0, "Tab"),
                        (UIA_ListItemControlTypeId.0, "ListItem"),
                        (UIA_TreeItemControlTypeId.0, "TreeItem"),
                        (UIA_DataItemControlTypeId.0, "DataItem"),
                        (UIA_CheckBoxControlTypeId.0, "CheckBox"),
                        (UIA_SplitButtonControlTypeId.0, "SplitButton"),
                        (UIA_EditControlTypeId.0, "Edit"),
                    ]
                };
                let Some((_, _, name, cx, cy, el)) =
                    find_best_target_in_root(&uia, &root, wr, &types, &t_low)
                else {
                    return Err(format!("Elemen desktop '{}' tidak ditemukan.", tgt_str));
                };
                if !invoke_or_click_element(&el, hwnd, cx, cy, is_type) {
                    return Err("Gagal berinteraksi dengan elemen desktop.".to_string());
                }
                if is_type {
                    std::thread::sleep(Duration::from_millis(70));
                    if !type_text.is_empty() {
                        send_unicode_text(&type_text);
                    }
                    if post_key.as_deref().map(|k| k.eq_ignore_ascii_case("enter")).unwrap_or(false) {
                        std::thread::sleep(Duration::from_millis(50));
                        let _ = win::send_keys("enter");
                    }
                    return Ok(format!("Teks diketik ke \"{}\".", name));
                }
                Ok(format!("Elemen \"{}\" diklik.", name))
            })();
            if init_ok {
                CoUninitialize();
            }
            res
        })
        .join()
        .unwrap_or_else(|_| Err("Worker aksi desktop terhenti.".to_string()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::{compute_wheel_delta, format_interactive_tag, is_youtube_skip_ad_label};

    #[test]
    fn youtube_skip_ad_label_matcher() {
        assert!(is_youtube_skip_ad_label("Lewati iklan"));
        assert!(is_youtube_skip_ad_label("  Lewati  "));
        assert!(is_youtube_skip_ad_label("Skip Ad"));
        assert!(is_youtube_skip_ad_label("Skip Ads"));
        assert!(is_youtube_skip_ad_label("Skip"));

        assert!(!is_youtube_skip_ad_label(""));
        assert!(!is_youtube_skip_ad_label("Skip navigation"));
        assert!(!is_youtube_skip_ad_label("Lewati ke konten utama"));
        assert!(!is_youtube_skip_ad_label("Skip forward 10 seconds"));
        assert!(!is_youtube_skip_ad_label("Lewati iklan dalam 4 detik"));
    }

    #[test]
    fn wheel_delta_and_state_tag_formatting() {
        assert_eq!(compute_wheel_delta("down", None), -600);
        assert_eq!(compute_wheel_delta("up", Some(3)), 360);
        assert_eq!(compute_wheel_delta("atas", Some(20)), 1440);
        assert_eq!(compute_wheel_delta("down", Some(0)), -120);

        assert_eq!(format_interactive_tag("Jakarta", ""), "\"Jakarta\"");
        assert_eq!(
            format_interactive_tag("Jakarta", "[checked]"),
            "\"Jakarta\" [checked]"
        );
    }

    #[test]
    fn element_table_format_and_find_and_hash() {
        let e1 = super::ElementEntry {
            id: 1,
            role: "Button".to_string(),
            name: "Export".to_string(),
            rect: (100, 200, 80, 30),
            cx: 140,
            cy: 215,
            norm_x: 842,
            norm_y: 120,
            enabled: true,
            is_password: false,
            ..Default::default()
        };
        let e2 = super::ElementEntry {
            id: 2,
            role: "Edit".to_string(),
            name: "Password".to_string(),
            rect: (100, 260, 200, 30),
            cx: 200,
            cy: 275,
            norm_x: 200,
            norm_y: 300,
            enabled: true,
            is_password: true,
            ..Default::default()
        };
        let mut t1 = super::ElementTable {
            hwnd: 1234,
            pid: 5678,
            window_title: "Demo App".to_string(),
            screen_w: 1920,
            screen_h: 1080,
            elements: vec![e1.clone(), e2.clone()],
            hash: 0,
        };
        t1.hash = super::compute_element_table_hash(&t1.elements);

        let llm = t1.format_for_llm(4000);
        assert!(llm.contains("#1 [Button] \"Export\" @ 842 120"), "got:\n{llm}");
        assert!(llm.contains("#2 [Edit] [pw]"), "password must be tagged [pw], got:\n{llm}");
        assert!(!llm.contains("secret"), "never expose password value");

        assert_eq!(t1.find_by_id(1).map(|e| e.name.as_str()), Some("Export"));
        assert!(t1.find_by_id(99).is_none());

        // Truncation respects max_chars.
        let short = t1.format_for_llm(40);
        assert!(short.chars().count() <= 45);

        // Hash stability: identical inputs produce identical hash; changing enabled/name changes hash.
        let h_same = super::compute_element_table_hash(&[e1.clone(), e2.clone()]);
        assert_eq!(t1.hash, h_same);
        let mut e1_disabled = e1;
        e1_disabled.enabled = false;
        let h_diff = super::compute_element_table_hash(&[e1_disabled, e2]);
        assert_ne!(t1.hash, h_diff);
    }

    #[test]
    fn password_masking_sanitizes_values() {
        let pw = super::ElementEntry {
            id: 5,
            role: "Edit".to_string(),
            name: "super_secret_value".to_string(),
            norm_x: 500,
            norm_y: 500,
            enabled: true,
            is_password: true,
            ..Default::default()
        };
        let table = super::ElementTable {
            window_title: "Login".to_string(),
            elements: vec![pw],
            ..Default::default()
        };
        let out = table.format_for_llm(2000);
        assert!(out.contains("[pw]"));
        assert!(!out.contains("super_secret_value"));
    }
}

// ---------------------------------------------------------------------------
// Perception Engine: Element Table (batched CacheRequest), Background Mode,
// and Drive Mode User-Yield Guard.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct ElementEntry {
    pub id: u32,
    pub role: String,
    pub name: String,
    pub automation_id: String,
    pub help_text: String,
    pub rect: (i32, i32, i32, i32), // (x, y, w, h)
    pub cx: i32,
    pub cy: i32,
    pub norm_x: u16, // 0..1000
    pub norm_y: u16, // 0..1000
    pub enabled: bool,
    pub is_password: bool,
    pub is_dialog: bool,
    pub hwnd: isize,
    pub pid: u32,
    pub runtime_id: Vec<i32>,
}

#[derive(Debug, Clone, Default)]
pub struct ElementTable {
    pub hwnd: isize,
    pub pid: u32,
    pub window_title: String,
    pub screen_w: i32,
    pub screen_h: i32,
    pub elements: Vec<ElementEntry>,
    pub hash: u64,
}

impl ElementTable {
    pub fn format_for_llm(&self, max_chars: usize) -> String {
        let mut out = String::new();
        let header = format!(
            "Window: {} (hwnd={} pid={} count={})\n",
            self.window_title,
            self.hwnd,
            self.pid,
            self.elements.len()
        );
        if header.chars().count() <= max_chars {
            out.push_str(&header);
        } else {
            return out;
        }

        for el in &self.elements {
            let line = if el.is_password {
                format!(
                    "#{} [{}] [pw] @ {} {}{}\n",
                    el.id,
                    el.role,
                    el.norm_x,
                    el.norm_y,
                    if el.enabled { "" } else { " [disabled]" }
                )
            } else {
                let clean_name: String = el
                    .name
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(80)
                    .collect();
                let dlg = if el.is_dialog { " [dialog]" } else { "" };
                let dis = if el.enabled { "" } else { " [disabled]" };
                format!(
                    "#{} [{}] \"{}\" @ {} {}{}{}\n",
                    el.id, el.role, clean_name, el.norm_x, el.norm_y, dlg, dis
                )
            };
            if out.chars().count() + line.chars().count() > max_chars {
                break;
            }
            out.push_str(&line);
        }
        out
    }

    pub fn find_by_id(&self, id: u32) -> Option<&ElementEntry> {
        self.elements.iter().find(|e| e.id == id)
    }
}

pub fn compute_element_table_hash(elements: &[ElementEntry]) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut h = FNV_OFFSET;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
    };
    for e in elements {
        mix(&e.id.to_le_bytes());
        mix(e.role.as_bytes());
        mix(&[0]);
        if e.is_password {
            mix(b"[pw]");
        } else {
            mix(e.name.as_bytes());
        }
        mix(&[0]);
        mix(&e.rect.0.to_le_bytes());
        mix(&e.rect.1.to_le_bytes());
        mix(&e.rect.2.to_le_bytes());
        mix(&e.rect.3.to_le_bytes());
        mix(&[u8::from(e.enabled)]);
    }
    h
}

static LAST_ELEMENT_TABLE: OnceLock<Mutex<ElementTable>> = OnceLock::new();

fn store_element_table(table: &ElementTable) {
    let slot = LAST_ELEMENT_TABLE.get_or_init(|| Mutex::new(ElementTable::default()));
    if let Ok(mut g) = slot.lock() {
        *g = table.clone();
    }
}

pub fn cached_element_table() -> Option<ElementTable> {
    let slot = LAST_ELEMENT_TABLE.get_or_init(|| Mutex::new(ElementTable::default()));
    slot.lock()
        .ok()
        .filter(|t| t.hwnd != 0 || !t.elements.is_empty())
        .map(|t| t.clone())
}

fn role_name_for_control_type(ct: i32) -> &'static str {
    if ct == UIA_ButtonControlTypeId.0 {
        "Button"
    } else if ct == UIA_EditControlTypeId.0 {
        "Edit"
    } else if ct == UIA_HyperlinkControlTypeId.0 {
        "Link"
    } else if ct == UIA_MenuItemControlTypeId.0 {
        "MenuItem"
    } else if ct == UIA_TabItemControlTypeId.0 {
        "Tab"
    } else if ct == UIA_ListItemControlTypeId.0 {
        "ListItem"
    } else if ct == UIA_TreeItemControlTypeId.0 {
        "TreeItem"
    } else if ct == UIA_DataItemControlTypeId.0 {
        "DataItem"
    } else if ct == UIA_CheckBoxControlTypeId.0 {
        "CheckBox"
    } else if ct == UIA_RadioButtonControlTypeId.0 {
        "Radio"
    } else if ct == UIA_ComboBoxControlTypeId.0 {
        "ComboBox"
    } else if ct == UIA_SliderControlTypeId.0 {
        "Slider"
    } else if ct == UIA_SplitButtonControlTypeId.0 {
        "SplitButton"
    } else if ct == UIA_TextControlTypeId.0 {
        "Text"
    } else if ct == UIA_GroupControlTypeId.0 {
        "Group"
    } else {
        "Control"
    }
}

fn rect_contains_point(r: (i32, i32, i32, i32), px: i32, py: i32) -> bool {
    px >= r.0 && px <= r.0 + r.2 && py >= r.1 && py <= r.1 + r.3
}

fn norm_coord(val: i32, max_val: i32) -> u16 {
    if max_val <= 0 {
        return 0;
    }
    ((val.clamp(0, max_val) as i64 * 1000) / max_val as i64).clamp(0, 1000) as u16
}

fn pick_target_hwnd(target_hwnd: Option<isize>) -> isize {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        if let Some(h) = target_hwnd {
            if h != 0 {
                return h;
            }
        }
        let self_pid = std::process::id();
        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid != 0 && pid != self_pid {
                return fg.0 as isize;
            }
        }
        let windows = enum_visible_windows();
        for w in windows {
            if w.stem != "selabar" && w.stem != "desknotch" {
                return w.hwnd;
            }
        }
        0
    }
}

/// Captures a compact, numbered UIA element table using ONE batched `IUIAutomationCacheRequest`.
/// Never calls `ValuePattern` on password fields or their descendants.
pub fn capture_element_table(target_hwnd: Option<isize>, max_items: usize) -> ElementTable {
    use windows::Win32::UI::Accessibility::{
        UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId,
        UIA_HelpTextPropertyId, UIA_IsDialogPropertyId, UIA_IsEnabledPropertyId,
        UIA_IsPasswordPropertyId, UIA_NamePropertyId, UIA_ProcessIdPropertyId,
        UIA_WindowIsModalPropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, GetWindowTextW, GetWindowThreadProcessId, SM_CXSCREEN, SM_CYSCREEN,
    };

    let hwnd = pick_target_hwnd(target_hwnd);
    let (screen_w, screen_h) = unsafe {
        (
            GetSystemMetrics(SM_CXSCREEN).max(1),
            GetSystemMetrics(SM_CYSCREEN).max(1),
        )
    };
    if hwnd == 0 || max_items == 0 {
        return ElementTable {
            screen_w,
            screen_h,
            ..Default::default()
        };
    }

    let (pid, window_title) = unsafe {
        let h = HWND(hwnd as *mut _);
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(h, &mut buf).max(0) as usize;
        (p, String::from_utf16_lossy(&buf[..len]))
    };

    let elements = std::thread::spawn(move || unsafe {
        let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let out = (|| -> Vec<ElementEntry> {
            let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(
                &CUIAutomation,
                None,
                CLSCTX_INPROC_SERVER,
            ) else {
                return Vec::new();
            };
            let Ok(root) = uia.ElementFromHandle(HWND(hwnd as *mut _)) else {
                return Vec::new();
            };
            let Ok(cache) = uia.CreateCacheRequest() else {
                return Vec::new();
            };
            for prop in [
                UIA_BoundingRectanglePropertyId,
                UIA_ProcessIdPropertyId,
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_AutomationIdPropertyId,
                UIA_HelpTextPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_ClassNamePropertyId,
                UIA_IsDialogPropertyId,
                UIA_WindowIsModalPropertyId,
            ] {
                let _ = cache.AddProperty(prop);
            }

            let types = [
                (UIA_ButtonControlTypeId.0, "Button"),
                (UIA_HyperlinkControlTypeId.0, "Link"),
                (UIA_EditControlTypeId.0, "Edit"),
                (UIA_MenuItemControlTypeId.0, "MenuItem"),
                (UIA_TabItemControlTypeId.0, "Tab"),
                (UIA_ListItemControlTypeId.0, "ListItem"),
                (UIA_TreeItemControlTypeId.0, "TreeItem"),
                (UIA_DataItemControlTypeId.0, "DataItem"),
                (UIA_CheckBoxControlTypeId.0, "CheckBox"),
                (UIA_RadioButtonControlTypeId.0, "Radio"),
                (UIA_ComboBoxControlTypeId.0, "ComboBox"),
                (UIA_SliderControlTypeId.0, "Slider"),
                (UIA_SplitButtonControlTypeId.0, "SplitButton"),
            ];
            let Some(cond) = build_or_control_type_condition(&uia, &types) else {
                return Vec::new();
            };
            let Ok(arr) = root.FindAllBuildCache(TreeScope_Descendants, &cond, &cache) else {
                return Vec::new();
            };

            let count = arr.Length().unwrap_or(0).min((max_items * 6) as i32);
            let mut password_rects: Vec<(i32, i32, i32, i32)> = Vec::new();
            let mut collected: Vec<ElementEntry> = Vec::with_capacity(max_items.min(256));
            let mut next_id: u32 = 1;

            for i in 0..count {
                if collected.len() >= max_items {
                    break;
                }
                let Ok(el) = arr.GetElement(i) else { continue };
                let Ok(br) = el.CachedBoundingRectangle() else { continue };
                let bw = br.right - br.left;
                let bh = br.bottom - br.top;
                if bw < 6 || bh < 6 {
                    continue;
                }
                let rect = (br.left, br.top, bw, bh);
                let cx = br.left + bw / 2;
                let cy = br.top + bh / 2;

                let is_pw_self = el
                    .CachedIsPassword()
                    .map(|b| b.as_bool())
                    .unwrap_or(false);
                if is_pw_self {
                    password_rects.push(rect);
                }
                let is_password = is_pw_self
                    || password_rects
                        .iter()
                        .any(|pr| rect_contains_point(*pr, cx, cy));

                let ct = el.CachedControlType().map(|c| c.0).unwrap_or(0);
                let role = role_name_for_control_type(ct).to_string();
                let enabled = el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
                let el_pid = el.CachedProcessId().unwrap_or(pid as i32) as u32;
                let automation_id = el
                    .CachedAutomationId()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let help_text = el
                    .CachedHelpText()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let raw_name = el
                    .CachedName()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let name = if is_password {
                    String::new()
                } else {
                    raw_name
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(120)
                        .collect()
                };
                if !is_password && name.is_empty() && automation_id.is_empty() && help_text.is_empty()
                {
                    continue;
                }
                let is_dialog = el
                    .GetCachedPropertyValue(UIA_IsDialogPropertyId)
                    .ok()
                    .and_then(|v| {
                        let ptr = &v.Anonymous.Anonymous;
                        let inner = &**ptr;
                        if inner.vt == windows::Win32::System::Variant::VT_BOOL {
                            Some(inner.Anonymous.boolVal.as_bool())
                        } else {
                            None
                        }
                    })
                    .unwrap_or(false)
                    || el
                        .GetCachedPropertyValue(UIA_WindowIsModalPropertyId)
                        .ok()
                        .and_then(|v| {
                            let ptr = &v.Anonymous.Anonymous;
                            let inner = &**ptr;
                            if inner.vt == windows::Win32::System::Variant::VT_BOOL {
                                Some(inner.Anonymous.boolVal.as_bool())
                            } else {
                                None
                            }
                        })
                        .unwrap_or(false);

                let runtime_id = if is_password {
                    Vec::new()
                } else {
                    read_runtime_id(&el)
                };

                collected.push(ElementEntry {
                    id: next_id,
                    role,
                    name,
                    automation_id,
                    help_text,
                    rect,
                    cx,
                    cy,
                    norm_x: norm_coord(cx, screen_w),
                    norm_y: norm_coord(cy, screen_h),
                    enabled,
                    is_password,
                    is_dialog,
                    hwnd,
                    pid: el_pid,
                    runtime_id,
                });
                next_id += 1;
            }
            collected
        })();
        if init_ok {
            CoUninitialize();
        }
        out
    })
    .join()
    .unwrap_or_default();

    let hash = compute_element_table_hash(&elements);
    let table = ElementTable {
        hwnd,
        pid,
        window_title,
        screen_w,
        screen_h,
        elements,
        hash,
    };
    store_element_table(&table);
    table
}

// ---------------------------------------------------------------------------
// Background Mode actions (never steal cursor or foreground focus)
// ---------------------------------------------------------------------------

fn verify_hwnd_pid(hwnd: isize, expected_pid: u32) -> Result<HWND, String> {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    if hwnd == 0 {
        return Err("hwnd target tidak valid (0).".to_string());
    }
    let h = HWND(hwnd as *mut _);
    if expected_pid != 0 {
        unsafe {
            let mut actual_pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut actual_pid));
            if actual_pid != expected_pid {
                return Err(format!(
                    "Target PID berubah (diharapkan {}, aktual {}). Aksi dibatalkan demi keamanan.",
                    expected_pid, actual_pid
                ));
            }
        }
    }
    Ok(h)
}

unsafe fn find_element_in_hwnd_bg(
    uia: &IUIAutomation,
    elem: &ElementEntry,
) -> Option<IUIAutomationElement> {
    use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
    use windows::Win32::System::Variant::{VARIANT, VARIANT_0_0, VARIANT_0_0_0, VT_ARRAY, VT_I4};
    use windows::Win32::UI::Accessibility::UIA_RuntimeIdPropertyId;

    let root = uia.ElementFromHandle(HWND(elem.hwnd as *mut _)).ok()?;
    if !elem.runtime_id.is_empty() {
        let len = elem.runtime_id.len() as u32;
        let psa = SafeArrayCreateVector(VT_I4, 0, len);
        if !psa.is_null() {
            for (idx, val) in elem.runtime_id.iter().enumerate() {
                let i = idx as i32;
                let mut v = *val;
                let _ = SafeArrayPutElement(psa, &i, &mut v as *mut i32 as *mut _);
            }
            let mut var = VARIANT::default();
            var.Anonymous.Anonymous = core::mem::ManuallyDrop::new(VARIANT_0_0 {
                vt: windows::Win32::System::Variant::VARENUM(VT_ARRAY.0 | VT_I4.0),
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { parray: psa },
            });
            if let Ok(cond) = uia.CreatePropertyCondition(UIA_RuntimeIdPropertyId, &var) {
                if let Ok(found) = root.FindFirst(TreeScope_Descendants, &cond) {
                    return Some(found);
                }
            }
        }
    }

    // Fallback: match by name & approximate center within the same hwnd only.
    if !elem.name.is_empty() {
        let true_cond = uia.CreateTrueCondition().ok()?;
        let arr = root.FindAll(TreeScope_Descendants, &true_cond).ok()?;
        let count = arr.Length().unwrap_or(0).min(800);
        for i in 0..count {
            let Ok(cand) = arr.GetElement(i) else { continue };
            let Ok(nm) = cand.CurrentName() else { continue };
            if nm.to_string().trim().eq_ignore_ascii_case(elem.name.trim()) {
                if let Ok(br) = cand.CurrentBoundingRectangle() {
                    let cx = (br.left + br.right) / 2;
                    let cy = (br.top + br.bottom) / 2;
                    if (cx - elem.cx).abs() <= 24 && (cy - elem.cy).abs() <= 24 {
                        return Some(cand);
                    }
                }
            }
        }
    }
    None
}

fn run_with_bg_element<F>(elem: &ElementEntry, f: F) -> Result<String, String>
where
    F: FnOnce(&IUIAutomationElement) -> Result<String, String> + Send + 'static,
{
    let _ = verify_hwnd_pid(elem.hwnd, elem.pid)?;
    let elem_clone = elem.clone();
    std::thread::spawn(move || unsafe {
        let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let res = (|| -> Result<String, String> {
            let uia = CoCreateInstance::<_, IUIAutomation>(
                &CUIAutomation,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|e| format!("UIA init gagal: {:?}", e))?;
            let el = find_element_in_hwnd_bg(&uia, &elem_clone)
                .ok_or_else(|| "Elemen tidak ditemukan lagi di jendela target.".to_string())?;
            f(&el)
        })();
        if init_ok {
            CoUninitialize();
        }
        res
    })
    .join()
    .unwrap_or_else(|_| Err("Worker UIA background terhenti.".to_string()))
}

pub fn bg_press_element(elem: &ElementEntry) -> Result<String, String> {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationExpandCollapsePattern, ExpandCollapseState_Collapsed,
        UIA_ExpandCollapsePatternId,
    };

    let res = run_with_bg_element(elem, |el| unsafe {
        if let Ok(inv) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            if inv.Invoke().is_ok() {
                return Ok("Element invoked via InvokePattern.".to_string());
            }
        }
        if let Ok(tog) = el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
            if tog.Toggle().is_ok() {
                return Ok("Element toggled via TogglePattern.".to_string());
            }
        }
        if let Ok(sel) =
            el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
        {
            if sel.Select().is_ok() {
                return Ok("Element selected via SelectionItemPattern.".to_string());
            }
        }
        if let Ok(ec) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
            UIA_ExpandCollapsePatternId,
        ) {
            let st = ec.CurrentExpandCollapseState().ok();
            let op_ok = if st == Some(ExpandCollapseState_Collapsed) {
                ec.Expand().is_ok()
            } else {
                ec.Collapse().is_ok()
            };
            if op_ok {
                return Ok("Element toggled via ExpandCollapsePattern.".to_string());
            }
        }
        if let Ok(acc) = el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
            UIA_LegacyIAccessiblePatternId,
        ) {
            if acc.DoDefaultAction().is_ok() {
                return Ok("Element activated via LegacyIAccessible::DoDefaultAction.".to_string());
            }
        }
        Err("No supported UIA press pattern.".to_string())
    });

    if res.is_ok() {
        return res;
    }
    bg_click_xy(elem.hwnd, elem.pid, elem.cx, elem.cy, false)
}

pub fn bg_type_element(elem: &ElementEntry, text: &str) -> Result<String, String> {
    let text_owned = text.to_string();
    let res = run_with_bg_element(elem, move |el| unsafe {
        if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            let bstr = windows_core::BSTR::from(text_owned.as_str());
            if vp.SetValue(&bstr).is_ok() {
                return Ok("Text set via ValuePattern.".to_string());
            }
        }
        Err("ValuePattern not supported on target element.".to_string())
    });
    if res.is_ok() {
        return res;
    }
    // Background fallback: post WM_CHAR directly to the verified hwnd after focusing element.
    let h = verify_hwnd_pid(elem.hwnd, elem.pid)?;
    let _ = bg_focus_element(elem);
    unsafe {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CHAR};
        for ch in text.encode_utf16() {
            let _ = PostMessageW(Some(h), WM_CHAR, WPARAM(ch as usize), LPARAM(0));
        }
    }
    Ok("Text posted via WM_CHAR.".to_string())
}

pub fn bg_focus_element(elem: &ElementEntry) -> Result<String, String> {
    run_with_bg_element(elem, |el| unsafe {
        el.SetFocus()
            .map(|_| "Element focused via UIA SetFocus.".to_string())
            .map_err(|e| format!("SetFocus gagal: {:?}", e))
    })
}

fn pack_lparam_xy(x: i32, y: i32) -> windows::Win32::Foundation::LPARAM {
    let lo = (x as i16 as u16) as u32;
    let hi = ((y as i16 as u16) as u32) << 16;
    windows::Win32::Foundation::LPARAM((lo | hi) as isize)
}

pub fn bg_click_xy(
    hwnd: isize,
    expected_pid: u32,
    sx: i32,
    sy: i32,
    right_click: bool,
) -> Result<String, String> {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
    };

    let h = verify_hwnd_pid(hwnd, expected_pid)?;
    unsafe {
        let mut pt = POINT { x: sx, y: sy };
        let _ = ScreenToClient(h, &mut pt);
        let lp = pack_lparam_xy(pt.x, pt.y);
        if right_click {
            let _ = PostMessageW(Some(h), WM_RBUTTONDOWN, WPARAM(0x0002), lp);
            let _ = PostMessageW(Some(h), WM_RBUTTONUP, WPARAM(0), lp);
            Ok(format!("Background right-click posted at ({}, {}).", pt.x, pt.y))
        } else {
            let _ = PostMessageW(Some(h), WM_LBUTTONDOWN, WPARAM(0x0001), lp);
            let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), lp);
            Ok(format!("Background click posted at ({}, {}).", pt.x, pt.y))
        }
    }
}

pub fn bg_double_click_xy(
    hwnd: isize,
    expected_pid: u32,
    sx: i32,
    sy: i32,
) -> Result<String, String> {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    };

    let h = verify_hwnd_pid(hwnd, expected_pid)?;
    unsafe {
        let mut pt = POINT { x: sx, y: sy };
        let _ = ScreenToClient(h, &mut pt);
        let lp = pack_lparam_xy(pt.x, pt.y);
        let _ = PostMessageW(Some(h), WM_LBUTTONDOWN, WPARAM(0x0001), lp);
        let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), lp);
        let _ = PostMessageW(Some(h), WM_LBUTTONDBLCLK, WPARAM(0x0001), lp);
        let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), lp);
        Ok(format!("Background double-click posted at ({}, {}).", pt.x, pt.y))
    }
}

pub fn bg_scroll_xy(
    hwnd: isize,
    expected_pid: u32,
    sx: i32,
    sy: i32,
    wheel_delta: i32,
) -> Result<String, String> {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEWHEEL};

    let h = verify_hwnd_pid(hwnd, expected_pid)?;
    unsafe {
        let delta_hi = ((wheel_delta as i16 as u16) as usize) << 16;
        let lp = pack_lparam_xy(sx, sy);
        let _ = PostMessageW(Some(h), WM_MOUSEWHEEL, WPARAM(delta_hi), lp);
        Ok(format!("Background scroll delta={} posted at ({}, {}).", wheel_delta, sx, sy))
    }
}

fn vk_from_key_name(key: &str) -> Option<u32> {
    match key.trim().to_lowercase().as_str() {
        "enter" | "return" => Some(0x0D),
        "tab" => Some(0x09),
        "esc" | "escape" => Some(0x1B),
        "space" => Some(0x20),
        "backspace" | "back" => Some(0x08),
        "delete" | "del" => Some(0x2E),
        "up" => Some(0x26),
        "down" => Some(0x28),
        "left" => Some(0x25),
        "right" => Some(0x27),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pgup" | "pageup" => Some(0x21),
        "pgdn" | "pagedown" => Some(0x22),
        "f1" => Some(0x70),
        "f2" => Some(0x71),
        "f3" => Some(0x72),
        "f4" => Some(0x73),
        "f5" => Some(0x74),
        "f6" => Some(0x75),
        "f7" => Some(0x76),
        "f8" => Some(0x77),
        "f9" => Some(0x78),
        "f10" => Some(0x79),
        "f11" => Some(0x7A),
        "f12" => Some(0x7B),
        other if other.len() == 1 => {
            let c = other.as_bytes()[0].to_ascii_uppercase();
            if c.is_ascii_alphanumeric() {
                Some(c as u32)
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn bg_send_key(hwnd: isize, expected_pid: u32, key_spec: &str) -> Result<String, String> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CHAR, WM_KEYDOWN, WM_KEYUP};

    let spec = key_spec.trim();
    if spec.is_empty() {
        return Err("key_spec kosong.".to_string());
    }
    let low = spec.to_lowercase();
    if low.contains('+')
        && (low.contains("ctrl") || low.contains("alt") || low.contains("shift") || low.contains("win"))
    {
        return Err(format!(
            "Kombinasi modifier '{}' memerlukan mode Drive (Background Mode tidak dapat mengirim chord modifier via PostMessageW).",
            spec
        ));
    }

    let h = verify_hwnd_pid(hwnd, expected_pid)?;
    if let Some(vk) = vk_from_key_name(spec) {
        unsafe {
            let _ = PostMessageW(Some(h), WM_KEYDOWN, WPARAM(vk as usize), LPARAM(0));
            let _ = PostMessageW(
                Some(h),
                WM_KEYUP,
                WPARAM(vk as usize),
                LPARAM(0xC000_0001u32 as isize),
            );
        }
        Ok(format!("Background key '{}' posted.", spec))
    } else if spec.chars().count() == 1 {
        let ch = spec.chars().next().unwrap();
        unsafe {
            let _ = PostMessageW(Some(h), WM_CHAR, WPARAM(ch as usize), LPARAM(0));
        }
        Ok(format!("Background char '{}' posted.", ch))
    } else {
        Err(format!("Tombol '{}' tidak dikenali untuk Background Mode.", spec))
    }
}

// ---------------------------------------------------------------------------
// Drive Mode User-Yield Guard, Calm Pre-Click, Editable Check & Paced Typing
// (ported from DeskDive control/motion.rs & desktop/win32.rs, Apache-2.0/MIT)
// ---------------------------------------------------------------------------

/// Unique tag stamped in `SendInput` `dwExtraInfo` for all synthetic SelaBar events.
pub const SELABAR_SYNTHETIC_INPUT_TAG: usize = 0x5345_4C41;

/// Verifies whether the focused control inside `hwnd` is genuinely editable before typing
/// (`GetGUIThreadInfo` + menu/modal/enabled checks + `Scintilla` / `Edit` / `RichEdit` readonly flags).
/// Returns `None` when uncertain (e.g. Chromium/Electron custom text inputs).
pub fn is_focused_control_editable(hwnd_raw: isize) -> Option<bool> {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetGUIThreadInfo, GetWindowLongW, SendMessageTimeoutW, GUITHREADINFO,
        GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE, GWL_STYLE,
        SMTO_ABORTIFHUNG,
    };

    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut gui).is_err()
            || gui.hwndActive != hwnd
            || gui.hwndFocus.0.is_null()
        {
            return None;
        }
        let focus = gui.hwndFocus;
        let blocked = GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE | GUI_INMOVESIZE;
        if (gui.flags.0 & blocked.0) != 0 || !IsWindowEnabled(focus).as_bool() {
            return Some(false);
        }
        let mut cbuf = [0u16; 128];
        let clen = GetClassNameW(focus, &mut cbuf);
        if clen <= 0 {
            return None;
        }
        let class = String::from_utf16_lossy(&cbuf[..clen as usize]).to_ascii_lowercase();
        if class == "scintilla" {
            const SCI_GETREADONLY: u32 = 2140;
            let mut readonly = 0usize;
            let ok = SendMessageTimeoutW(
                focus,
                SCI_GETREADONLY,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut readonly),
            );
            return (ok.0 != 0).then_some(readonly == 0);
        }
        if class == "edit" || class.starts_with("richedit") {
            const ES_READONLY: i32 = 0x0800;
            let style = GetWindowLongW(focus, GWL_STYLE);
            return Some((style & ES_READONLY) == 0);
        }
        // Browsers/custom canvases often manage editable focus inside a single HWND.
        None
    }
}

/// DeskDive-style `Calm` pre-click guard: waits `duration_ms` (e.g. 120–300ms) while watching
/// the physical cursor and mouse buttons. Returns `false` immediately if the user moves
/// >= `max_drift_px` (e.g. 6px) or holds a mouse button or presses a non-Return key.
pub fn calm_guard_before_click(duration_ms: u64, max_drift_px: i32) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_SPACE,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetPhysicalCursorPos;

    if duration_ms == 0 {
        return true;
    }
    let _px = crate::backend::screen_ring::PhysicalPixels::enter();
    unsafe {
        let mut start_pt = POINT::default();
        let has_pt = GetPhysicalCursorPos(&mut start_pt).is_ok();
        let deadline = std::time::Instant::now() + Duration::from_millis(duration_ms);
        let threshold = max_drift_px.max(1);

        while std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(16));
            if GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0
                || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0
                || GetAsyncKeyState(VK_MBUTTON.0 as i32) < 0
                || GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0
                || GetAsyncKeyState(VK_SPACE.0 as i32) < 0
            {
                return false;
            }
            if has_pt {
                let mut cur = POINT::default();
                if GetPhysicalCursorPos(&mut cur).is_ok()
                    && ((cur.x - start_pt.x).abs() >= threshold
                        || (cur.y - start_pt.y).abs() >= threshold)
                {
                    return false;
                }
            }
        }
        true
    }
}

/// Sends short text directly via `KEYEVENTF_UNICODE` (`VK_PACKET`) with a 15ms gap between
/// characters so Windows 11 Notepad / Electron inputs never drop or duplicate characters
/// (verified fix from DeskDive `src/desktop/win32.rs`).
pub fn type_text_paced(text: &str) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, VIRTUAL_KEY,
    };

    const CHAR_GAP: Duration = Duration::from_millis(15);
    for (idx, ch) in text.chars().enumerate() {
        if idx > 0 {
            std::thread::sleep(CHAR_GAP);
        }
        let mut units = [0u16; 2];
        let encoded = ch.encode_utf16(&mut units);
        let mut batch = Vec::with_capacity(encoded.len() * 2);
        for &u in encoded.iter() {
            batch.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: SELABAR_SYNTHETIC_INPUT_TAG,
                    },
                },
            });
            batch.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYBD_EVENT_FLAGS(KEYEVENTF_UNICODE.0 | KEYEVENTF_KEYUP.0),
                        time: 0,
                        dwExtraInfo: SELABAR_SYNTHETIC_INPUT_TAG,
                    },
                },
            });
        }
        let sent = unsafe { SendInput(&batch, std::mem::size_of::<INPUT>() as i32) };
        if sent != batch.len() as u32 {
            return Err("SendInput type_text_paced gagal".to_string());
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct DriveYieldGuard {
    cursor_x: i32,
    cursor_y: i32,
    last_input_tick: u32,
}

impl DriveYieldGuard {
    pub fn capture() -> Self {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        use windows::Win32::UI::WindowsAndMessaging::GetPhysicalCursorPos;
        let _px = crate::backend::screen_ring::PhysicalPixels::enter();
        unsafe {
            let mut pt = POINT::default();
            let _ = GetPhysicalCursorPos(&mut pt);
            let mut lii = LASTINPUTINFO {
                cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            let _ = GetLastInputInfo(&mut lii);
            Self {
                cursor_x: pt.x,
                cursor_y: pt.y,
                last_input_tick: lii.dwTime,
            }
        }
    }

    pub fn user_interfered(&self) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        use windows::Win32::UI::WindowsAndMessaging::GetPhysicalCursorPos;
        let _px = crate::backend::screen_ring::PhysicalPixels::enter();
        unsafe {
            let mut pt = POINT::default();
            if GetPhysicalCursorPos(&mut pt).is_ok() {
                let dx = (pt.x - self.cursor_x).abs();
                let dy = (pt.y - self.cursor_y).abs();
                if dx > 12 || dy > 12 {
                    return true;
                }
            }
            let mut lii = LASTINPUTINFO {
                cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            if GetLastInputInfo(&mut lii).as_bool() && lii.dwTime != self.last_input_tick {
                return true;
            }
            false
        }
    }
}

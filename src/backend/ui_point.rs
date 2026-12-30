//! What control sits at a point or has the focus, and what state it is in.
//!
//! The agent uses this to check a target before clicking it and to report the result ("Bold,
//! aktif"), so the model does not have to click again to find out.

use crate::backend::ui_auto::{read_runtime_id, role_name_for_control_type, ElementEntry};
use std::sync::mpsc;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::*;

/// A hung app must not hang the agent.
const UIA_BUDGET: Duration = Duration::from_millis(450);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PointInfo {
    pub role: String,
    pub name: String,
    /// "aktif", "nonaktif", "terpilih", "terbuka", "nilai 40"...
    pub state: String,
    pub enabled: bool,
    pub interactive: bool,
    /// `None` when UIA cannot tell (custom canvases, some Electron apps).
    pub editable: Option<bool>,
    pub password: bool,
    pub rect: (i32, i32, i32, i32),
    pub runtime_id: Vec<i32>,
}

impl PointInfo {
    /// `[Button] "Bold" (aktif)`
    pub fn describe(&self) -> String {
        let name: String = self.name.chars().take(60).collect();
        let mut out = format!("[{}]", self.role);
        if !name.is_empty() {
            out.push_str(&format!(" \"{name}\""));
        }
        let mut notes: Vec<&str> = Vec::new();
        if !self.enabled {
            notes.push("tidak bisa diklik/abu-abu");
        }
        if !self.state.is_empty() {
            notes.push(&self.state);
        }
        if !notes.is_empty() {
            out.push_str(&format!(" ({})", notes.join(", ")));
        }
        out
    }

    pub fn same_control(&self, other: &PointInfo) -> bool {
        if !self.runtime_id.is_empty() && !other.runtime_id.is_empty() {
            return self.runtime_id == other.runtime_id;
        }
        self.role == other.role && self.rect == other.rect
    }
}

/// Runs `f` with UI Automation on its own thread and gives up after `budget`.
fn with_uia<T, F>(budget: Duration, f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce(&IUIAutomation) -> Option<T> + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("selabar-uia-point".to_string())
        .spawn(move || unsafe {
            let _px = crate::backend::screen_ring::PhysicalPixels::enter();
            let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let out = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .ok()
                .and_then(|uia| f(&uia));
            let _ = tx.send(out);
            if init_ok {
                CoUninitialize();
            }
        })
        .ok()?;
    rx.recv_timeout(budget).ok().flatten()
}

fn is_interactive(ct: i32) -> bool {
    [
        UIA_ButtonControlTypeId,
        UIA_HyperlinkControlTypeId,
        UIA_EditControlTypeId,
        UIA_MenuItemControlTypeId,
        UIA_TabItemControlTypeId,
        UIA_ListItemControlTypeId,
        UIA_TreeItemControlTypeId,
        UIA_DataItemControlTypeId,
        UIA_CheckBoxControlTypeId,
        UIA_RadioButtonControlTypeId,
        UIA_ComboBoxControlTypeId,
        UIA_SliderControlTypeId,
        UIA_SplitButtonControlTypeId,
        UIA_SpinnerControlTypeId,
        UIA_HeaderItemControlTypeId,
    ]
    .iter()
    .any(|t| t.0 == ct)
}

unsafe fn state_of(el: &IUIAutomationElement, ct: i32, password: bool) -> String {
    if let Ok(t) = el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
        let now = t.CurrentToggleState().ok();
        return if now == Some(ToggleState_On) {
            "aktif"
        } else if now == Some(ToggleState_Off) {
            "nonaktif"
        } else {
            "sebagian aktif"
        }
        .to_string();
    }
    if let Ok(e) =
        el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
    {
        let now = e.CurrentExpandCollapseState().ok();
        if now == Some(ExpandCollapseState_Expanded) {
            return "terbuka".to_string();
        }
        if now == Some(ExpandCollapseState_Collapsed) {
            return "tertutup".to_string();
        }
    }
    if let Ok(s) =
        el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
    {
        if let Ok(on) = s.CurrentIsSelected() {
            return if on.as_bool() { "terpilih" } else { "tidak terpilih" }.to_string();
        }
    }
    if ct == UIA_SliderControlTypeId.0 || ct == UIA_SpinnerControlTypeId.0 {
        if let Ok(r) = el.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId) {
            if let (Ok(v), Ok(lo), Ok(hi)) = (r.CurrentValue(), r.CurrentMinimum(), r.CurrentMaximum()) {
                return format!("nilai {v:.4} dari {lo:.4} sampai {hi:.4}");
            }
        }
    }
    if !password && (ct == UIA_EditControlTypeId.0 || ct == UIA_ComboBoxControlTypeId.0) {
        if let Ok(v) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            let text: String = v
                .CurrentValue()
                .map(|b| b.to_string())
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(60)
                .collect();
            return if text.is_empty() { "kosong".to_string() } else { format!("isi \"{text}\"") };
        }
    }
    String::new()
}

unsafe fn editable_of(el: &IUIAutomationElement, ct: i32) -> Option<bool> {
    if let Ok(v) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
        if ct == UIA_EditControlTypeId.0 || ct == UIA_ComboBoxControlTypeId.0 || ct == UIA_DocumentControlTypeId.0 {
            return v.CurrentIsReadOnly().ok().map(|r| !r.as_bool());
        }
    }
    if ct == UIA_EditControlTypeId.0 {
        return Some(true);
    }
    // Only controls that can never hold a caret are a firm "no". A focused grid cell or tree item
    // often opens an editor as soon as typing starts.
    let never = [
        UIA_ButtonControlTypeId,
        UIA_HyperlinkControlTypeId,
        UIA_MenuItemControlTypeId,
        UIA_TabItemControlTypeId,
        UIA_CheckBoxControlTypeId,
        UIA_RadioButtonControlTypeId,
        UIA_SplitButtonControlTypeId,
        UIA_ImageControlTypeId,
    ];
    never.iter().any(|t| t.0 == ct).then_some(false)
}

unsafe fn info_of(el: &IUIAutomationElement) -> Option<PointInfo> {
    let ct = el.CurrentControlType().ok()?.0;
    let r = el.CurrentBoundingRectangle().unwrap_or_default();
    let password = el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
    let label = |b: windows_core::Result<windows_core::BSTR>| {
        b.map(|s| s.to_string().split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    };
    let mut name = label(el.CurrentName());
    if name.is_empty() {
        name = label(el.CurrentHelpText());
    }
    Some(PointInfo {
        role: role_name_for_control_type(ct).to_string(),
        name: name.chars().take(120).collect(),
        state: state_of(el, ct, password),
        enabled: el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
        interactive: is_interactive(ct),
        editable: editable_of(el, ct),
        password,
        rect: (r.left, r.top, r.right - r.left, r.bottom - r.top),
        runtime_id: read_runtime_id(el),
    })
}

/// The clickable control at a screen point. The icon or label inside a button resolves to the
/// button.
pub fn element_at(x: i32, y: i32) -> Option<PointInfo> {
    with_uia(UIA_BUDGET, move |uia| unsafe {
        let hit = uia.ElementFromPoint(POINT { x, y }).ok()?;
        let first = info_of(&hit)?;
        if first.interactive {
            return Some(first);
        }
        if let Ok(walker) = uia.ControlViewWalker() {
            let mut cur = hit;
            for _ in 0..4 {
                let Ok(parent) = walker.GetParentElement(&cur) else { break };
                let Some(info) = info_of(&parent) else { break };
                if info.interactive {
                    return Some(info);
                }
                cur = parent;
            }
        }
        Some(first)
    })
}

pub fn focused_element() -> Option<PointInfo> {
    with_uia(UIA_BUDGET, |uia| unsafe { info_of(&uia.GetFocusedElement().ok()?) })
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect()
}

/// Whether `field` (text up to the caret, or the whole field) shows that `typed` arrived. Editors
/// change line breaks and spacing, so only visible characters count.
fn text_arrived(field: &str, typed: &str) -> bool {
    let typed = squash(typed);
    let tail: String = {
        let n = typed.chars().count();
        typed.chars().skip(n.saturating_sub(40)).collect()
    };
    !tail.is_empty() && squash(field).contains(&tail)
}

/// Reads back the focused field. `None` when the app does not expose its text.
pub fn typed_text_arrived(typed: &str) -> Option<bool> {
    let typed = typed.to_string();
    with_uia(UIA_BUDGET, move |uia| unsafe {
        let el = uia.GetFocusedElement().ok()?;
        if el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) {
            return None;
        }
        if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            if let Some(range) = tp
                .GetSelection()
                .ok()
                .filter(|s| s.Length().unwrap_or(0) > 0)
                .and_then(|s| s.GetElement(0).ok())
            {
                let back = (typed.chars().count() as i32 + 24).min(400);
                let _ = range.MoveEndpointByUnit(
                    TextPatternRangeEndpoint_Start,
                    TextUnit_Character,
                    -back,
                );
                if let Ok(before_caret) = range.GetText(1_000) {
                    if text_arrived(&before_caret.to_string(), &typed) {
                        return Some(true);
                    }
                }
            }
        }
        let vp = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?;
        let value = vp.CurrentValue().ok()?.to_string();
        if text_arrived(&value, &typed) {
            return Some(true);
        }
        // An empty value next to typed text usually means the app does not publish it.
        (!value.is_empty()).then_some(false)
    })
}

#[derive(Debug)]
pub enum Located {
    Here(ElementEntry),
    Gone,
    /// The app did not answer in time or gives no stable id; the old position is the best guess.
    Unknown,
}

/// Where a listed element is now. The model may act on it seconds after seeing the list.
pub fn refresh_element(elem: &ElementEntry) -> Located {
    if elem.runtime_id.is_empty() {
        return Located::Unknown;
    }
    let old = elem.clone();
    with_uia(Duration::from_millis(900), move |uia| unsafe {
        // Usually nothing moved, and the point still hits the same control.
        if let Ok(hit) = uia.ElementFromPoint(POINT { x: old.cx, y: old.cy }) {
            if read_runtime_id(&hit) == old.runtime_id {
                return moved(&hit, &old).map(Located::Here);
            }
        }
        let root = uia.ElementFromHandle(HWND(old.hwnd as *mut _)).ok()?;
        Some(
            crate::backend::ui_auto::find_by_runtime_id(uia, &root, &old.runtime_id)
                .and_then(|el| moved(&el, &old))
                .map_or(Located::Gone, Located::Here),
        )
    })
    .unwrap_or(Located::Unknown)
}

/// True when the focused field holds more than `limit` characters, i.e. a document and not an input.
pub fn focused_text_is_long(limit: i32) -> bool {
    with_uia(UIA_BUDGET, move |uia| unsafe {
        let el = uia.GetFocusedElement().ok()?;
        if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            if let Ok(text) = tp.DocumentRange().and_then(|r| r.GetText(limit + 1)) {
                return Some(text.len() as i32 > limit);
            }
        }
        let vp = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?;
        Some(vp.CurrentValue().ok()?.len() as i32 > limit)
    })
    .unwrap_or(false)
}

unsafe fn moved(el: &IUIAutomationElement, old: &ElementEntry) -> Option<ElementEntry> {
    let r = el.CurrentBoundingRectangle().ok()?;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w < 2 || h < 2 {
        return None;
    }
    Some(ElementEntry {
        rect: (r.left, r.top, w, h),
        cx: r.left + w / 2,
        cy: r.top + h / 2,
        enabled: el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
        ..old.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_tells_the_model_what_it_clicked_and_its_state() {
        let mut p = PointInfo {
            role: "Button".into(),
            name: "Bold".into(),
            state: "aktif".into(),
            enabled: true,
            ..Default::default()
        };
        assert_eq!(p.describe(), "[Button] \"Bold\" (aktif)");
        p.enabled = false;
        assert_eq!(p.describe(), "[Button] \"Bold\" (tidak bisa diklik/abu-abu, aktif)");
        p.name.clear();
        p.state.clear();
        p.enabled = true;
        assert_eq!(p.describe(), "[Button]");
    }

    #[test]
    fn typed_text_is_found_despite_reflowed_spacing() {
        assert!(text_arrived("Halo dunia", "Halo dunia"));
        assert!(text_arrived("judul\r\nHalo\u{a0}dunia", "Halo dunia"));
        assert!(text_arrived("a\nb\nc", "a\r\nb\r\nc"));
        let long = "kata ".repeat(200) + "akhir";
        assert!(text_arrived(&long, &long));
        assert!(!text_arrived("Search", "Halo dunia"));
        assert!(!text_arrived("", "x"));
        assert!(!text_arrived("abc", "  "));
    }

    #[test]
    fn same_control_prefers_the_runtime_id() {
        let a = PointInfo { runtime_id: vec![1, 2], rect: (0, 0, 5, 5), ..Default::default() };
        let moved = PointInfo { rect: (50, 0, 5, 5), ..a.clone() };
        let other = PointInfo { runtime_id: vec![9], ..a.clone() };
        assert!(a.same_control(&moved));
        assert!(!a.same_control(&other));
    }
}

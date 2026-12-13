use crate::backend::store::StoreManager;
use crate::events::{DisplayInfo, HwndHandle};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MonitorFromWindow,
    HDC, HMONITOR, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};

const MONITORINFOF_PRIMARY: u32 = 1;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetWindow, GetWindowLongPtrW, GetWindowRect, IsIconic,
    IsWindowVisible, SetWindowPos, ShowWindow, GWL_EXSTYLE, GW_HWNDPREV, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOREDRAW, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WS_EX_TOPMOST,
};

#[link(name = "dwmapi")]
extern "system" {
    fn DwmGetWindowAttribute(
        hwnd: *mut std::ffi::c_void,
        dwAttribute: u32,
        pvAttribute: *mut std::ffi::c_void,
        cbAttribute: u32,
    ) -> i32;
}

#[derive(Debug, Clone)]
pub struct PhysicalMonitorInfo {
    pub id: String,
    pub phys_x: i32,
    pub phys_y: i32,
    pub phys_w: u32,
    pub phys_h: u32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_w: u32,
    pub work_h: u32,
    pub scale_factor: f64,
    pub is_primary: bool,
}

unsafe extern "system" fn enum_mon_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<PhysicalMonitorInfo>);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut MONITORINFOEXW as *mut _).as_bool() {
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..len]);
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = if dpi_x > 0 { dpi_x as f64 / 96.0 } else { 1.0 };

        let rc = info.monitorInfo.rcMonitor;
        let wc = info.monitorInfo.rcWork;
        let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;

        list.push(PhysicalMonitorInfo {
            id: name,
            phys_x: rc.left,
            phys_y: rc.top,
            phys_w: (rc.right - rc.left).max(1) as u32,
            phys_h: (rc.bottom - rc.top).max(1) as u32,
            work_x: wc.left,
            work_y: wc.top,
            work_w: (wc.right - wc.left).max(1) as u32,
            work_h: (wc.bottom - wc.top).max(1) as u32,
            scale_factor: scale,
            is_primary,
        });
    }
    BOOL(1)
}

pub fn enumerate_monitors() -> Vec<PhysicalMonitorInfo> {
    let mut list = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_mon_proc),
            LPARAM(&mut list as *mut Vec<PhysicalMonitorInfo> as isize),
        );
    }
    list
}

pub fn get_displays_info() -> Vec<DisplayInfo> {
    enumerate_monitors()
        .into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let s = if m.scale_factor > 0.0 {
                m.scale_factor
            } else {
                1.0
            };
            let w_log = (m.phys_w as f64 / s).round() as u32;
            let h_log = (m.phys_h as f64 / s).round() as u32;
            let res = format!("{}×{}", w_log, h_log);
            let name = if m.id.is_empty() {
                format!("Display {}", idx + 1)
            } else {
                m.id.clone()
            };
            let label = if m.is_primary {
                format!("{} (Primary - {})", name, res)
            } else {
                format!("{} ({})", name, res)
            };
            DisplayInfo {
                id: name,
                label,
                x: (m.phys_x as f64 / s).round() as i32,
                y: (m.phys_y as f64 / s).round() as i32,
                width: w_log,
                height: h_log,
                work_x: (m.work_x as f64 / s).round() as i32,
                work_y: (m.work_y as f64 / s).round() as i32,
                work_width: (m.work_w as f64 / s).round() as u32,
                work_height: (m.work_h as f64 / s).round() as u32,
                scale_factor: s,
                is_primary: m.is_primary,
            }
        })
        .collect()
}

static NOTCH_UI_SCALE_PCT: AtomicU32 = AtomicU32::new(100);
static IN_Z_SYNC: AtomicBool = AtomicBool::new(false);
static IN_DISPLAY_SYNC: AtomicBool = AtomicBool::new(false);

pub fn is_in_z_sync() -> bool {
    IN_Z_SYNC.load(Ordering::Relaxed)
}

pub fn is_in_display_sync() -> bool {
    IN_DISPLAY_SYNC.load(Ordering::Relaxed)
}

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorGeometry {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale_factor: f64,
    pub eff_scale: f64,
    pub monitor_id: String,
}

pub fn set_notch_ui_scale(scale: f32) {
    let pct = (scale.clamp(0.75, 1.35) * 100.0).round() as u32;
    NOTCH_UI_SCALE_PCT.store(pct, Ordering::Relaxed);
}

pub fn notch_ui_scale() -> f64 {
    (NOTCH_UI_SCALE_PCT.load(Ordering::Relaxed).max(75) as f64) / 100.0
}

pub fn monitor_for_cursor(
    monitors: &[PhysicalMonitorInfo],
    cx: i32,
    cy: i32,
) -> Option<&PhysicalMonitorInfo> {
    if monitors.is_empty() {
        return None;
    }
    if let Some(m) = monitors.iter().find(|m| {
        let right = m.phys_x + m.phys_w as i32;
        let bottom = m.phys_y + m.phys_h as i32;
        cx >= m.phys_x && cx < right && cy >= m.phys_y && cy < bottom
    }) {
        return Some(m);
    }
    monitors.iter().min_by_key(|m| {
        let max_x = m.phys_x + (m.phys_w as i32).saturating_sub(1);
        let max_y = m.phys_y + (m.phys_h as i32).saturating_sub(1);
        let nx = cx.clamp(m.phys_x, max_x.max(m.phys_x));
        let ny = cy.clamp(m.phys_y, max_y.max(m.phys_y));
        let dx = (cx - nx) as i64;
        let dy = (cy - ny) as i64;
        dx * dx + dy * dy
    })
}

pub fn resolve_target_monitor<'a>(
    monitors: &'a [PhysicalMonitorInfo],
    selected_id: &str,
    cursor_phys: Option<(i32, i32)>,
) -> Option<&'a PhysicalMonitorInfo> {
    if monitors.is_empty() {
        return None;
    }
    let primary_or_first = || {
        monitors
            .iter()
            .find(|m| m.is_primary)
            .unwrap_or(&monitors[0])
    };
    let sel = selected_id.trim();
    if matches!(sel, "cursor" | "follow" | "all") {
        if let Some((cx, cy)) = cursor_phys {
            if let Some(m) = monitor_for_cursor(monitors, cx, cy) {
                return Some(m);
            }
        }
        return Some(primary_or_first());
    }
    if sel.is_empty() || sel == "primary" {
        return Some(primary_or_first());
    }
    Some(
        monitors
            .iter()
            .find(|m| m.id == sel)
            .unwrap_or_else(primary_or_first),
    )
}

pub fn compute_notch_window_geometry(
    target: &PhysicalMonitorInfo,
    ui_scale: f32,
) -> MonitorGeometry {
    let ui_scale_clamped = ui_scale.clamp(0.75, 1.35) as f64;
    let mon_scale = target.scale_factor.clamp(0.5, 4.0);
    let eff_scale = mon_scale * ui_scale_clamped;
    let max_log_w = 1140.0_f64;
    let min_w = 320.min(target.phys_w.max(1));
    let target_w = ((max_log_w * eff_scale).round() as u32)
        .min(target.phys_w)
        .max(min_w);
    let target_x = target.phys_x + ((target.phys_w as i32 - target_w as i32) / 2);
    let min_h = 160.min(target.phys_h.max(1));
    let target_h = ((410.0 * eff_scale).round() as u32)
        .min(target.phys_h)
        .max(min_h);
    MonitorGeometry {
        x: target_x,
        y: target.phys_y,
        w: target_w,
        h: target_h,
        scale_factor: mon_scale,
        eff_scale,
        monitor_id: target.id.clone(),
    }
}

pub fn should_follow_cursor_switch(
    current_mon_id: &str,
    cursor_mon: &PhysicalMonitorInfo,
    cursor_y: i32,
    dwell_ms: u64,
    is_open: bool,
    is_dragging: bool,
) -> bool {
    if is_open || is_dragging || cursor_mon.id == current_mon_id {
        return false;
    }
    let top_band = (64.0 * cursor_mon.scale_factor.max(1.0)).round() as i32;
    cursor_y <= cursor_mon.phys_y + top_band || dwell_ms >= 450
}

pub fn current_cursor_phys() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

pub fn monitor_top_for_rect(rect: RECT) -> Option<i32> {
    unsafe {
        let hmon = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            return None;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            Some(mi.rcMonitor.top)
        } else {
            None
        }
    }
}

unsafe fn monitor_info_from_hmonitor(hmon: HMONITOR) -> Option<PhysicalMonitorInfo> {
    if hmon.is_invalid() {
        return None;
    }
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(hmon, &mut info as *mut MONITORINFOEXW as *mut _).as_bool() {
        return None;
    }
    let len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    let id = String::from_utf16_lossy(&info.szDevice[..len]);
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    let scale = if dpi_x > 0 { dpi_x as f64 / 96.0 } else { 1.0 };
    let rc = info.monitorInfo.rcMonitor;
    let wc = info.monitorInfo.rcWork;
    let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
    Some(PhysicalMonitorInfo {
        id,
        phys_x: rc.left,
        phys_y: rc.top,
        phys_w: (rc.right - rc.left).max(1) as u32,
        phys_h: (rc.bottom - rc.top).max(1) as u32,
        work_x: wc.left,
        work_y: wc.top,
        work_w: (wc.right - wc.left).max(1) as u32,
        work_h: (wc.bottom - wc.top).max(1) as u32,
        scale_factor: scale,
        is_primary,
    })
}

/// Fast-path monitor check for Follow-Cursor mode.
/// Compares Win32 `HMONITOR` handles directly first so staying on the same monitor costs zero allocations.
pub fn cursor_monitor_if_different(
    hwnd: HwndHandle,
    cur_x: i32,
    cur_y: i32,
) -> Option<(String, PhysicalMonitorInfo)> {
    if !hwnd.is_valid() {
        return None;
    }
    unsafe {
        let raw_hwnd = windows::Win32::Foundation::HWND(hwnd.0 as *mut _);
        let pt_mon = MonitorFromPoint(POINT { x: cur_x, y: cur_y }, MONITOR_DEFAULTTONEAREST);
        let win_mon = MonitorFromWindow(raw_hwnd, MONITOR_DEFAULTTONEAREST);
        if pt_mon.is_invalid() || pt_mon.0 == win_mon.0 {
            return None;
        }
        let cursor_info = monitor_info_from_hmonitor(pt_mon)?;
        let win_id = monitor_info_from_hmonitor(win_mon)
            .map(|m| m.id)
            .unwrap_or_default();
        Some((win_id, cursor_info))
    }
}

pub fn target_window_geometry(store: &StoreManager) -> Option<(i32, i32, u32, u32, f64)> {
    let settings = store.get_settings();
    let ui_scale = settings.notch_scale();
    set_notch_ui_scale(ui_scale);
    let monitors = enumerate_monitors();
    let cursor = current_cursor_phys();
    let target = resolve_target_monitor(&monitors, &settings.selected_display_id, cursor)?;
    let geom = compute_notch_window_geometry(target, ui_scale);
    Some((geom.x, geom.y, geom.w, geom.h, geom.eff_scale))
}

pub fn sync_notch_window_to_monitor(
    hwnd: HwndHandle,
    store: &StoreManager,
    explicit_monitor_id: Option<&str>,
) -> Option<MonitorGeometry> {
    if !hwnd.is_valid() {
        return None;
    }
    struct DisplaySyncGuard;
    impl Drop for DisplaySyncGuard {
        fn drop(&mut self) {
            IN_DISPLAY_SYNC.store(false, Ordering::Relaxed);
        }
    }

    let settings = store.get_settings();
    let ui_scale = settings.notch_scale();
    set_notch_ui_scale(ui_scale);
    let monitors = enumerate_monitors();
    let sel = explicit_monitor_id.unwrap_or(&settings.selected_display_id);
    let cursor = current_cursor_phys();
    let target = resolve_target_monitor(&monitors, sel, cursor)?;
    let geom = compute_notch_window_geometry(target, ui_scale);

    if !IN_DISPLAY_SYNC.swap(true, Ordering::Relaxed) {
        let _guard = DisplaySyncGuard;
        unsafe {
            let raw_hwnd = windows::Win32::Foundation::HWND(hwnd.0 as *mut _);
            let _ = SetWindowPos(
                raw_hwnd,
                None,
                geom.x,
                geom.y,
                geom.w as i32,
                geom.h as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    sync_zorder_with_myfinder(hwnd);
    Some(geom)
}

pub fn sync_notch_window(hwnd: HwndHandle, store: &StoreManager) -> Option<(i32, i32, u32, u32, f64)> {
    let geom = sync_notch_window_to_monitor(hwnd, store, None)?;
    Some((geom.x, geom.y, geom.w, geom.h, geom.eff_scale))
}

pub fn window_scale_factor(hwnd: HwndHandle) -> f64 {
    let ui_scale = notch_ui_scale();
    if !hwnd.is_valid() {
        return ui_scale;
    }
    unsafe {
        let dpi = GetDpiForWindow(windows::Win32::Foundation::HWND(hwnd.0 as *mut _));
        let dpi_scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
        dpi_scale * ui_scale
    }
}

unsafe fn is_window_uncloaked_visible(hwnd: windows::Win32::Foundation::HWND) -> bool {
    if !IsWindowVisible(hwnd).as_bool() {
        return false;
    }
    const DWMWA_CLOAKED: u32 = 14;
    let mut cloaked: u32 = 0;
    let hr = DwmGetWindowAttribute(
        hwnd.0,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut std::ffi::c_void,
        std::mem::size_of::<u32>() as u32,
    );
    hr != 0 || cloaked == 0
}

pub fn monitor_top_for_hwnd(hwnd: HwndHandle) -> Option<i32> {
    if !hwnd.is_valid() {
        return None;
    }
    unsafe {
        let raw_hwnd = windows::Win32::Foundation::HWND(hwnd.0 as *mut _);
        let hmon = MonitorFromWindow(raw_hwnd, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            return None;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            Some(mi.rcMonitor.top)
        } else {
            None
        }
    }
}

unsafe fn scan_zorder_above(
    notch_hwnd: windows::Win32::Foundation::HWND,
    nr: RECT,
    has_nr: bool,
    mon_top: i32,
) -> (bool, bool) {
    let nr_cx = if has_nr { (nr.left + nr.right) / 2 } else { 0 };
    let mut competitor_above = false;
    let mut shell_flyout_above = false;
    let mut cur = GetWindow(notch_hwnd, GW_HWNDPREV).ok();
    let mut steps = 0usize;
    while let Some(prev) = cur {
        if prev.0.is_null() || steps >= 240 {
            break;
        }
        steps += 1;
        if IsWindowVisible(prev).as_bool() && !IsIconic(prev).as_bool() {
            let mut r = RECT::default();
            let has_r =
                GetWindowRect(prev, &mut r).is_ok() && r.right > r.left && r.bottom > r.top;
            let rw = if has_r { r.right - r.left } else { 0 };
            let rh = if has_r { r.bottom - r.top } else { 0 };
            let top_ref = if has_nr { nr.top.min(mon_top) } else { mon_top };
            // Detect ANY visible uncloaked non-flyout window (short or full-height, e.g. WorkerW / browsers / bars)
            // positioned above SelaBar whose rectangle intersects the top notch strip.
            let overlaps_notch_strip = has_r
                && rw >= 24
                && rh >= 12
                && r.top <= top_ref + 64
                && r.bottom > top_ref
                && (!has_nr || (r.right > nr_cx - 320 && r.left < nr_cx + 320));
            let maybe_shell_overlay = has_r && rw >= 200 && rh >= 200;

            if overlaps_notch_strip || maybe_shell_overlay {
                if is_window_uncloaked_visible(prev) {
                    let mut cbuf = [0u16; 128];
                    let clen = GetClassNameW(prev, &mut cbuf);
                    let cname = if clen > 0 {
                        String::from_utf16_lossy(&cbuf[..clen as usize])
                    } else {
                        String::new()
                    };
                    if maybe_shell_overlay
                        && matches!(cname.as_str(), "MultitaskingViewFrame" | "ScreenClippingHost")
                    {
                        shell_flyout_above = true;
                    }
                    // Keep bottom Windows taskbar exempt, but if a top-bar shell (e.g. WaCOS creates its own
                    // `Shell_TrayWnd` top menu bar at y=0..38) overlaps the notch strip, keep SelaBar above it.
                    let base_exempt = matches!(
                        cname.as_str(),
                        "MultitaskingViewFrame"
                            | "ScreenClippingHost"
                            | "Windows.UI.Core.CoreWindow"
                            | "XamlExplorerHostIslandWindow"
                            | "ForegroundStaging"
                            | "TaskListThumbnailWnd"
                            | "NotifyIconOverflowWindow"
                            | "SelaBarSettingsWnd"
                            | "IME"
                            | "MSCTFIME UI"
                            | "Default IME"
                    ) || (!overlaps_notch_strip
                        && matches!(cname.as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"));
                    if !base_exempt {
                        let clow = cname.to_ascii_lowercase();
                        let is_dock_bar = clow.starts_with("mydock")
                            || clow.starts_with("myfinder")
                            || clow.contains("finderbar")
                            || clow.contains("mydock")
                            || clow.contains("wacos");
                        let top_tray = overlaps_notch_strip
                            && matches!(cname.as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd");
                        if is_dock_bar || top_tray || overlaps_notch_strip {
                            competitor_above = true;
                            break;
                        }
                    }
                }
            }
        }
        cur = GetWindow(prev, GW_HWNDPREV).ok();
    }
    (competitor_above, shell_flyout_above)
}

pub fn sync_zorder_with_myfinder(hwnd: HwndHandle) {
    if !hwnd.is_valid() {
        return;
    }
    unsafe {
        let notch_hwnd = windows::Win32::Foundation::HWND(hwnd.0 as *mut _);
        let was_iconic = IsIconic(notch_hwnd).as_bool();
        if was_iconic {
            let _ = ShowWindow(notch_hwnd, SW_SHOWNOACTIVATE);
        }
        if !IsWindowVisible(notch_hwnd).as_bool() {
            return;
        }
        let ex = GetWindowLongPtrW(notch_hwnd, GWL_EXSTYLE);
        let has_topmost = (ex & (WS_EX_TOPMOST.0 as isize)) != 0;

        let mut nr = RECT::default();
        let has_nr = GetWindowRect(notch_hwnd, &mut nr).is_ok();
        let mon_top = monitor_top_for_hwnd(hwnd).unwrap_or(if has_nr { nr.top } else { 0 });
        let y_drifted = was_iconic || (has_nr && (nr.top != mon_top || nr.top <= -25000));

        let (competitor_above, shell_flyout_above) = scan_zorder_above(notch_hwnd, nr, has_nr, mon_top);

        if (y_drifted || !has_topmost || competitor_above) && !shell_flyout_above {
            struct ResetGuard;
            impl Drop for ResetGuard {
                fn drop(&mut self) {
                    IN_Z_SYNC.store(false, Ordering::Relaxed);
                }
            }
            if IN_Z_SYNC.swap(true, Ordering::Relaxed) {
                return;
            }
            let _guard = ResetGuard;
            let flags = if y_drifted {
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW
            } else {
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW
            };
            let target_x = if nr.left <= -25000 { 0 } else { nr.left };
            let _ = SetWindowPos(notch_hwnd, Some(HWND_TOPMOST), target_x, mon_top, 0, 0, flags);

            // If a rival topmost window, WaCOS top bar, or Show Desktop WorkerW stayed above us,
            // perform a silent NOTOPMOST -> TOPMOST band re-insert.
            if competitor_above || was_iconic {
                let (still_above, _) = scan_zorder_above(notch_hwnd, nr, has_nr, mon_top);
                if still_above || was_iconic {
                    let nudge = SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOACTIVATE
                        | SWP_NOOWNERZORDER
                        | SWP_NOREDRAW
                        | SWP_SHOWWINDOW;
                    let _ = SetWindowPos(notch_hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, nudge);
                    let _ = SetWindowPos(notch_hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, nudge);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_mon(id: &str, x: i32, y: i32, w: u32, h: u32, scale: f64, is_primary: bool) -> PhysicalMonitorInfo {
        PhysicalMonitorInfo {
            id: id.to_string(),
            phys_x: x,
            phys_y: y,
            phys_w: w,
            phys_h: h,
            work_x: x,
            work_y: y,
            work_w: w,
            work_h: h.saturating_sub(48),
            scale_factor: scale,
            is_primary,
        }
    }

    #[test]
    fn multi_display_selects_specific_secondary_with_negative_left_coords() {
        let primary = mk_mon(r"\\.\DISPLAY1", 0, 0, 1920, 1200, 1.0, true);
        let left_ext = mk_mon(r"\\.\DISPLAY2", -2560, 0, 2560, 1440, 1.0, false);
        let mons = [primary, left_ext];

        let target = resolve_target_monitor(&mons, r"\\.\DISPLAY2", None).unwrap();
        assert_eq!(target.id, r"\\.\DISPLAY2");
        let geom = compute_notch_window_geometry(target, 1.0);
        assert_eq!(geom.y, 0);
        assert_eq!(geom.w, 1140);
        assert_eq!(geom.x, -2560 + (2560 - 1140) / 2);
        assert_eq!(geom.h, 410);
    }

    #[test]
    fn multi_display_handles_stacked_and_vertically_offset_monitors() {
        let primary = mk_mon(r"\\.\DISPLAY1", 0, 0, 1920, 1080, 1.0, true);
        let stacked_top = mk_mon(r"\\.\DISPLAY2", 0, -1080, 2560, 1080, 1.25, false);
        let lower_right = mk_mon(r"\\.\DISPLAY3", 1920, 240, 1920, 1080, 1.5, false);
        let mons = [primary, stacked_top, lower_right];

        let top_t = resolve_target_monitor(&mons, r"\\.\DISPLAY2", None).unwrap();
        let top_g = compute_notch_window_geometry(top_t, 1.0);
        assert_eq!(top_g.y, -1080);
        assert_eq!(top_g.eff_scale, 1.25);

        let low_t = resolve_target_monitor(&mons, r"\\.\DISPLAY3", None).unwrap();
        let low_g = compute_notch_window_geometry(low_t, 1.0);
        assert_eq!(low_g.y, 240);
        assert_eq!(low_g.x, 1920 + (1920 - low_g.w as i32) / 2);
    }

    #[test]
    fn multi_display_falls_back_to_primary_when_selected_unplugged() {
        let primary = mk_mon(r"\\.\DISPLAY1", 0, 0, 1920, 1200, 1.0, true);
        let secondary = mk_mon(r"\\.\DISPLAY2", 1920, 0, 2560, 1440, 1.0, false);
        let mons = [secondary, primary];

        let fallback = resolve_target_monitor(&mons, r"\\.\DISPLAY9", None).unwrap();
        assert_eq!(fallback.id, r"\\.\DISPLAY1");
        assert!(fallback.is_primary);
    }

    #[test]
    fn multi_display_follow_cursor_switches_on_top_edge_or_dwell_and_locks_while_open() {
        let primary = mk_mon(r"\\.\DISPLAY1", 0, 0, 1920, 1200, 1.0, true);
        let ext = mk_mon(r"\\.\DISPLAY2", -1920, 120, 1920, 1080, 1.25, false);
        let mons = [primary.clone(), ext.clone()];

        // Cursor in negative-coordinate secondary monitor resolves cleanly
        let resolved = resolve_target_monitor(&mons, "cursor", Some((-900, 500))).unwrap();
        assert_eq!(resolved.id, r"\\.\DISPLAY2");

        // Same monitor: never switch
        assert!(!should_follow_cursor_switch(
            r"\\.\DISPLAY2",
            &ext,
            130,
            2000,
            false,
            false
        ));
        // Locked when notch is open or dragging
        assert!(!should_follow_cursor_switch(
            r"\\.\DISPLAY1",
            &ext,
            130,
            2000,
            true,
            false
        ));
        assert!(!should_follow_cursor_switch(
            r"\\.\DISPLAY1",
            &ext,
            500,
            2000,
            false,
            true
        ));
        // Switches immediately on top-edge approach (<= phys_y + 80 at 1.25x)
        assert!(should_follow_cursor_switch(
            r"\\.\DISPLAY1",
            &ext,
            180,
            40,
            false,
            false
        ));
        // Mid-screen requires dwell >= 450ms
        assert!(!should_follow_cursor_switch(
            r"\\.\DISPLAY1",
            &ext,
            500,
            200,
            false,
            false
        ));
        assert!(should_follow_cursor_switch(
            r"\\.\DISPLAY1",
            &ext,
            500,
            450,
            false,
            false
        ));
    }

    #[test]
    fn multi_display_handles_mixed_dpi_and_narrow_portrait_monitor() {
        let portrait = mk_mon(r"\\.\DISPLAY2", 1920, -400, 1080, 1920, 1.5, false);
        let geom = compute_notch_window_geometry(&portrait, 1.14);
        assert!(geom.w <= portrait.phys_w);
        assert_eq!(geom.w, portrait.phys_w);
        assert_eq!(geom.x, portrait.phys_x);
        assert_eq!(geom.y, -400);
        assert!(geom.h <= portrait.phys_h);
    }
}

use crate::backend::display::window_scale_factor;
use crate::events::HwndHandle;
use crate::ui::d2d::{Color, D2dEngine};
use crate::ui::widgets::{CursorKind, KeyEvent, UiInput};
use crate::ui::window::{UiApp, WindowHost};
use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_MENU,
    VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW, IsIconic,
    KillTimer, LoadCursorW, LoadIconW, RegisterClassExW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HTCAPTION,
    HTCLIENT, IDC_ARROW, IDC_HAND, IDC_IBEAM, MINMAXINFO, SC_MAXIMIZE, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW, WINDOW_STYLE, WM_CHAR, WM_CLOSE, WM_DESTROY,
    WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDBLCLK, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR,
    WM_SIZE, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_MAXIMIZEBOX,
    WS_OVERLAPPEDWINDOW,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_SETTINGS_ID: usize = 2;

fn apply_dark_titlebar(hwnd: HWND) {
    type DwmSetAttrFn = unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32;
    unsafe {
        let dll: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
        let Ok(hmod) = LoadLibraryW(PCWSTR(dll.as_ptr())) else {
            return;
        };
        let Some(proc) = GetProcAddress(hmod, PCSTR(b"DwmSetWindowAttribute\0".as_ptr())) else {
            return;
        };
        let dwm_set: DwmSetAttrFn = std::mem::transmute(proc);
        let dark: u32 = 1;
        let _ = dwm_set(hwnd, 20, (&dark as *const u32).cast(), 4);
        let _ = dwm_set(hwnd, 19, (&dark as *const u32).cast(), 4);
        let caption_col: u32 = 0x0010_0C0B; // #0B0C10
        let _ = dwm_set(hwnd, 35, (&caption_col as *const u32).cast(), 4);
        let text_col: u32 = 0x00F0_E8E2; // #E2E8F0
        let _ = dwm_set(hwnd, 36, (&text_col as *const u32).cast(), 4);
        let border_col: u32 = 0x0036_2926; // #262936
        let _ = dwm_set(hwnd, 34, (&border_col as *const u32).cast(), 4);
    }
}

pub(crate) struct SettingsWindowHost<A: UiApp + 'static> {
    hwnd: HWND,
    anchor_hwnd: HWND,
    main_host: Weak<RefCell<WindowHost<A>>>,
    d2d: D2dEngine,
    input: UiInput,
    start_time: Instant,
    last_frame: Instant,
    pending_surrogate: Option<u16>,
    tracking_leave: bool,
    last_cursor: CursorKind,
    cached_scale: f32,
    visible: bool,
    timer_active: bool,
    timer_interval_ms: u32,
    desired_timer_ms: u32,
    follow_up_frames: u8,
}

impl<A: UiApp + 'static> SettingsWindowHost<A> {
    pub fn new(anchor_hwnd: HWND, main_host: Weak<RefCell<WindowHost<A>>>) -> Result<Self, String> {
        let d2d = D2dEngine::new()?;
        let now = Instant::now();
        let shared_start = main_host
            .upgrade()
            .and_then(|rc| rc.try_borrow().ok().map(|m| m.start_time))
            .unwrap_or(now);
        Ok(Self {
            hwnd: HWND::default(),
            anchor_hwnd,
            main_host,
            d2d,
            input: UiInput::default(),
            start_time: shared_start,
            last_frame: now,
            pending_surrogate: None,
            tracking_leave: false,
            last_cursor: CursorKind::Arrow,
            cached_scale: 1.0,
            visible: false,
            timer_active: false,
            timer_interval_ms: 0,
            desired_timer_ms: 0,
            follow_up_frames: 0,
        })
    }

    fn sync_timer(&mut self) {
        if !self.visible || self.hwnd.0.is_null() || self.desired_timer_ms == 0 {
            if self.timer_active && !self.hwnd.0.is_null() {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_SETTINGS_ID);
                }
                self.timer_active = false;
                self.timer_interval_ms = 0;
            }
            return;
        }
        // 16 ms while something moves, slower for a tooltip or caret, once a second when idle; none when hidden.
        let want_ms = self.desired_timer_ms.clamp(16, 1000);
        if !self.timer_active || self.timer_interval_ms != want_ms {
            self.timer_active = true;
            self.timer_interval_ms = want_ms;
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_SETTINGS_ID, want_ms, None);
            }
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible && !self.hwnd.0.is_null()
    }

    pub fn invalidate(&self) {
        if self.is_visible() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    pub fn show(self_rc: &Rc<RefCell<Self>>) {
        let mut needs_create = false;
        if let Ok(h) = self_rc.try_borrow() {
            needs_create = h.hwnd.0.is_null();
        }
        if needs_create {
            if let Err(e) = Self::create_hwnd(self_rc) {
                eprintln!("[SelaBar] Settings window create failed: {e}");
                return;
            }
        }

        let hwnd = {
            let Ok(mut h) = self_rc.try_borrow_mut() else {
                return;
            };
            h.visible = true;
            if !h.hwnd.0.is_null() {
                h.cached_scale = window_scale_factor(HwndHandle(h.hwnd.0 as isize)).max(0.5) as f32;
            }
            h.sync_timer();
            h.hwnd
        };

        if !hwnd.0.is_null() {
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                } else {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(Some(hwnd));
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    pub fn destroy(&mut self) {
        let hwnd = self.hwnd;
        self.hwnd = HWND::default();
        self.visible = false;
        if !hwnd.0.is_null() {
            unsafe {
                if self.timer_active {
                    let _ = KillTimer(Some(hwnd), TIMER_SETTINGS_ID);
                    self.timer_active = false;
                }
                let ptr =
                    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<SettingsWindowHost<A>>;
                if !ptr.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Rc::from_raw(ptr));
                }
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    fn create_hwnd(self_rc: &Rc<RefCell<Self>>) -> Result<(), String> {
        let (anchor, scale) = {
            let h = self_rc
                .try_borrow()
                .map_err(|_| "SettingsWindowHost busy".to_string())?;
            let sc = window_scale_factor(HwndHandle(h.anchor_hwnd.0 as isize)).max(0.75) as f32;
            (h.anchor_hwnd, sc)
        };

        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None)
                .map(|h| HINSTANCE(h.0))
                .unwrap_or_default();
            let class_name: Vec<u16> = "SelaBarSettingsWnd\0".encode_utf16().collect();
            let h_icon = LoadIconW(Some(hinst), PCWSTR(1usize as *const u16)).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(settings_wnd_proc::<A>),
                hInstance: hinst,
                hIcon: h_icon,
                hIconSm: h_icon,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let mon = MonitorFromWindow(anchor, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let (wx, wy, ww, wh) = if GetMonitorInfoW(mon, &mut mi).as_bool() {
                let work = mi.rcWork;
                let max_w = (work.right - work.left - 40).max(640);
                let max_h = (work.bottom - work.top - 40).max(480);
                let target_w = ((840.0 * scale).round() as i32).min(max_w);
                let target_h = ((640.0 * scale).round() as i32).min(max_h);
                let x = work.left + ((work.right - work.left - target_w) / 2).max(0);
                let y = work.top + ((work.bottom - work.top - target_h) / 2).max(0);
                (x, y, target_w, target_h)
            } else {
                (160, 100, (840.0 * scale) as i32, (640.0 * scale) as i32)
            };

            let title: Vec<u16> = "SelaBar Settings\0".encode_utf16().collect();
            let win_style = WINDOW_STYLE((WS_OVERLAPPEDWINDOW.0 & !WS_MAXIMIZEBOX.0) | WS_CLIPCHILDREN.0);
            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                win_style,
                wx,
                wy,
                ww,
                wh,
                None,
                None,
                Some(hinst),
                None,
            )
            .map_err(|e| format!("CreateWindowExW(Settings) failed: {e}"))?;

            apply_dark_titlebar(hwnd);
            let raw_ptr = Rc::into_raw(Rc::clone(self_rc));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);

            if let Ok(mut h) = self_rc.try_borrow_mut() {
                h.hwnd = hwnd;
                h.cached_scale = window_scale_factor(HwndHandle(hwnd.0 as isize)).max(0.5) as f32;
            }
        }
        Ok(())
    }

    fn paint(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        let mut ps = PAINTSTRUCT::default();
        let hdc = unsafe { BeginPaint(self.hwnd, &mut ps) };
        if hdc.is_invalid() {
            return;
        }

        let mut cr = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut cr);
        }
        let phys_w = (cr.right - cr.left).max(1) as u32;
        let phys_h = (cr.bottom - cr.top).max(1) as u32;
        let scale = self.cached_scale.max(0.5);
        let cw = phys_w as f32 / scale;
        let ch = phys_h as f32 / scale;

        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.1);
        self.last_frame = now;
        self.input.now_ms = (now - self.start_time).as_millis() as u64;
        self.input.dt = dt;

        let had_interaction = self.input.left_pressed
            || self.input.left_released
            || self.input.right_pressed
            || !self.input.keys.is_empty()
            || !self.input.chars.is_empty()
            || self.input.wheel_y.abs() > 0.01;
        if had_interaction {
            self.follow_up_frames = 2;
        }

        if self
            .d2d
            .begin_hwnd_frame(self.hwnd, phys_w, phys_h, scale, Color::rgb(11, 12, 16))
        {
            if let Some(main_rc) = self.main_host.upgrade() {
                if let Ok(mut main) = main_rc.try_borrow_mut() {
                    let (cursor, timer_ms) =
                        main.app
                            .render_settings_window(&mut self.d2d, &self.input, cw, ch);
                    self.last_cursor = cursor;
                    self.desired_timer_ms = timer_ms;
                }
            }
            self.d2d.end_frame();
        }

        if self.follow_up_frames > 0 {
            self.follow_up_frames -= 1;
            self.desired_timer_ms = 16;
        }

        unsafe {
            let _ = EndPaint(self.hwnd, &ps);
        }

        self.input.left_pressed = false;
        self.input.left_released = false;
        self.input.right_pressed = false;
        self.input.wheel_y = 0.0;
        self.input.wheel_x = 0.0;
        self.input.keys.clear();
        self.input.chars.clear();

        self.sync_timer();
        if had_interaction {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }
}

unsafe fn settings_from_hwnd<A: UiApp + 'static>(
    hwnd: HWND,
) -> Option<Rc<RefCell<SettingsWindowHost<A>>>> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<SettingsWindowHost<A>>;
    if ptr.is_null() {
        return None;
    }
    let rc = Rc::from_raw(ptr);
    let cloned = Rc::clone(&rc);
    std::mem::forget(rc);
    Some(cloned)
}

unsafe extern "system" fn settings_wnd_proc<A: UiApp + 'static>(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let scale = window_scale_factor(HwndHandle(hwnd.0 as isize)).max(0.75) as f32;
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = (680.0 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (500.0 * scale).round() as i32;
                return LRESULT(0);
            }
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let cursor_kind = settings_from_hwnd::<A>(hwnd)
                    .and_then(|rc| rc.try_borrow().ok().map(|h| h.last_cursor))
                    .unwrap_or(CursorKind::Arrow);
                let id = match cursor_kind {
                    CursorKind::Arrow => IDC_ARROW,
                    CursorKind::Pointer => IDC_HAND,
                    CursorKind::Text => IDC_IBEAM,
                };
                if let Ok(hc) = LoadCursorW(None, id) {
                    SetCursor(Some(hc));
                }
                return LRESULT(1);
            }
        }
        WM_MOUSEMOVE => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                let mut repaint_now = false;
                if let Ok(mut h) = rc.try_borrow_mut() {
                    let scale = h.cached_scale.max(0.5);
                    let nx = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                    let ny = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                    let moved = !h.input.mouse_inside
                        || (nx - h.input.mouse_x).abs() >= 0.75
                        || (ny - h.input.mouse_y).abs() >= 0.75;
                    h.input.mouse_x = nx;
                    h.input.mouse_y = ny;
                    h.input.mouse_inside = true;
                    if !h.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if TrackMouseEvent(&mut tme).is_ok() {
                            h.tracking_leave = true;
                        }
                    }
                    if moved {
                        if h.last_frame.elapsed() >= Duration::from_millis(14) {
                            repaint_now = true;
                        } else {
                            h.follow_up_frames = h.follow_up_frames.max(1);
                            h.desired_timer_ms = 16;
                            h.sync_timer();
                        }
                    }
                }
                if repaint_now {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.tracking_leave = false;
                    h.input.mouse_inside = false;
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let _ = SetFocus(Some(hwnd));
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    let scale = h.cached_scale.max(0.5);
                    h.input.mouse_x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_inside = true;
                    h.input.left_down = true;
                    h.input.left_pressed = true;
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    let scale = h.cached_scale.max(0.5);
                    h.input.mouse_x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                    h.input.left_down = false;
                    h.input.left_released = true;
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return LRESULT(0);
        }
        WM_RBUTTONDOWN => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    let scale = h.cached_scale.max(0.5);
                    h.input.mouse_x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_inside = true;
                    h.input.right_pressed = true;
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.input.wheel_y += delta;
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let alt = GetKeyState(VK_MENU.0 as i32) < 0;
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.input.keys.push(KeyEvent {
                        vk: wparam.0 as u32,
                        ctrl,
                        shift,
                        alt,
                    });
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                let unit = (wparam.0 & 0xFFFF) as u16;
                if let Ok(mut h) = rc.try_borrow_mut() {
                    if (0xD800..=0xDBFF).contains(&unit) {
                        h.pending_surrogate = Some(unit);
                    } else if (0xDC00..=0xDFFF).contains(&unit) {
                        if let Some(hi) = h.pending_surrogate.take() {
                            if let Some(Ok(ch)) = char::decode_utf16([hi, unit]).next() {
                                h.input.chars.push(ch);
                            }
                        }
                    } else {
                        h.pending_surrogate = None;
                        if let Some(ch) = char::from_u32(unit as u32) {
                            h.input.chars.push(ch);
                        }
                    }
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    let dpi = (wparam.0 & 0xFFFF) as f32;
                    h.cached_scale = if dpi >= 48.0 {
                        (dpi / 96.0).max(0.5)
                    } else {
                        window_scale_factor(HwndHandle(hwnd.0 as isize)).max(0.5) as f32
                    };
                }
            }
            if lparam.0 != 0 {
                let suggested = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
            return LRESULT(0);
        }
        WM_SIZE => {
            let _ = InvalidateRect(Some(hwnd), None, false);
            return LRESULT(0);
        }
        WM_TIMER => {
            if wparam.0 == TIMER_SETTINGS_ID {
                if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                    let should_paint = rc
                        .try_borrow()
                        .map(|h| h.visible && h.desired_timer_ms > 0)
                        .unwrap_or(false);
                    if should_paint {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                return LRESULT(0);
            }
        }
        WM_PAINT => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.paint();
                }
            }
            return LRESULT(0);
        }
        WM_SYSCOMMAND => {
            if (wparam.0 & 0xFFF0) == SC_MAXIMIZE as usize {
                return LRESULT(0);
            }
        }
        WM_NCLBUTTONDBLCLK => {
            if wparam.0 == HTCAPTION as usize {
                return LRESULT(0);
            }
        }
        WM_CLOSE => {
            if let Some(rc) = settings_from_hwnd::<A>(hwnd) {
                let main_weak = if let Ok(mut h) = rc.try_borrow_mut() {
                    h.visible = false;
                    h.desired_timer_ms = 0;
                    h.sync_timer();
                    h.main_host.clone()
                } else {
                    Weak::new()
                };
                if let Some(main_rc) = main_weak.upgrade() {
                    if let Ok(mut main) = main_rc.try_borrow_mut() {
                        main.on_settings_closed();
                    }
                }
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            return LRESULT(0);
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), TIMER_SETTINGS_ID);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<SettingsWindowHost<A>>;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(ptr));
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

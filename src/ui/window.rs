use crate::backend::click_through::{self, ClickThroughManager};
use crate::backend::display::{monitor_top_for_rect, sync_notch_window, sync_zorder_with_myfinder, window_scale_factor};
use crate::backend::store::StoreManager;
use crate::backend::win::capture_paste_target;
use crate::events::{
    HwndHandle, UiEvent, UiSender, WM_APP_REVEAL, WM_APP_START_FILE_DRAG, WM_APP_SYNC_ZORDER,
    WM_APP_WAKE,
};
use crate::ui::d2d::{D2dEngine, Rect};
use crate::ui::widgets::{CursorKind, KeyEvent, UiInput};
use crate::voice::hotkey::HotkeyManager;
use crossbeam_channel::Receiver;
use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_MENU,
    VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, IsIconic, KillTimer, LoadCursorW, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowDisplayAffinity, SetWindowLongPtrW, ShowWindow, TranslateMessage, UpdateLayeredWindow,
    UpdateLayeredWindowIndirect, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, GWLP_USERDATA, HTCLIENT,
    HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, MA_NOACTIVATE, MSG, SC_MINIMIZE,
    SIZE_MINIMIZED, SWP_NOMOVE, SWP_NOZORDER, SW_SHOWNOACTIVATE, ULW_ALPHA, UPDATELAYEREDWINDOWINFO,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOWPOS, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SETTINGCHANGE,
    WM_SIZE, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_TIMER, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

static LAST_Z_NUDGE_MS: AtomicU64 = AtomicU64::new(0);

const WM_MOUSELEAVE: u32 = 0x02A3;
const WA_INACTIVE: usize = 0;

const TIMER_RENDER_ID: usize = 1;
const WM_APP_TRAY_QUIT: u32 = WM_APP + 99;

#[derive(Debug, Clone)]
pub struct FrameDirectives {
    pub cursor: CursorKind,
    pub wants_focus: bool,
    pub capture_escape: bool,
    pub interactive_bounds: Vec<Rect>,
    pub hide_in_screenshots: bool,
    pub is_open: bool,
    pub is_animating: bool,
    /// Optional explicit timer cadence in ms (0 = derive from `is_animating` / `wants_focus`).
    /// Keeps active springs at 16ms while letting closed-strip equalizers / slow glows run at ~18 FPS (55ms).
    pub frame_interval_ms: u32,
    pub target_display_id: String,
    pub request_redraw: bool,
    pub start_file_drag: Option<String>,
}

impl Default for FrameDirectives {
    fn default() -> Self {
        Self {
            cursor: CursorKind::Arrow,
            wants_focus: false,
            capture_escape: false,
            interactive_bounds: Vec::new(),
            hide_in_screenshots: true,
            is_open: false,
            is_animating: false,
            frame_interval_ms: 0,
            target_display_id: String::new(),
            request_redraw: false,
            start_file_drag: None,
        }
    }
}

pub trait UiApp {
    /// Handles a background event; returns `true` when visual output may have changed.
    fn on_event(&mut self, ev: UiEvent) -> bool;
    /// Lightweight housekeeping on idle timer ticks (due reminders, calendar alerts, minute rollover).
    /// Returning `false` skips Direct2D rasterization and `UpdateLayeredWindow` completely.
    fn on_idle_tick(&mut self, now_ms: u64) -> bool;
    /// Conservative maximum logical Y needed for the upcoming frame so closed frames only
    /// clear/upload the top strip of the layered surface.
    fn predicted_dirty_bottom(&self, canvas_h: f32) -> f32;
    fn render(
        &mut self,
        d2d: &mut D2dEngine,
        input: &UiInput,
        canvas_w: f32,
        canvas_h: f32,
        scale: f32,
    ) -> FrameDirectives;
    fn take_open_settings_request(&mut self) -> bool {
        false
    }
    fn render_settings_window(
        &mut self,
        _d2d: &mut D2dEngine,
        _input: &UiInput,
        _canvas_w: f32,
        _canvas_h: f32,
    ) -> (CursorKind, u32) {
        (CursorKind::Arrow, 0)
    }
    fn on_settings_window_closed(&mut self) {}
    fn on_shutdown(&mut self) {}
}

#[derive(Default)]
pub(crate) struct DibSurface {
    pub(crate) mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    w: u32,
    h: u32,
}

impl DibSurface {
    pub(crate) fn ensure(&mut self, w: u32, h: u32) -> bool {
        let w = w.max(1);
        let h = h.max(1);
        if self.w == w && self.h == h && !self.mem_dc.is_invalid() && !self.bitmap.is_invalid() {
            return true;
        }
        self.destroy();
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return false;
            }
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // Top-down DIB matching Direct2D coordinates
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return false;
            };
            let old = SelectObject(dc, HGDIOBJ(bmp.0));
            self.mem_dc = dc;
            self.bitmap = bmp;
            self.old_obj = old;
            self.w = w;
            self.h = h;
            true
        }
    }

    fn destroy(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                }
                let _ = DeleteDC(self.mem_dc);
            }
            self.mem_dc = HDC::default();
            self.bitmap = HBITMAP::default();
            self.old_obj = HGDIOBJ::default();
            self.w = 0;
            self.h = 0;
        }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub(crate) struct WindowHost<A: UiApp> {
    hwnd: HWND,
    pub(crate) app: A,
    d2d: D2dEngine,
    dib: DibSurface,
    rx: Receiver<UiEvent>,
    click_through: ClickThroughManager,
    hotkeys: HotkeyManager,
    store: StoreManager,
    input: UiInput,
    pub(crate) start_time: Instant,
    last_frame: Instant,
    pending_surrogate: Option<u16>,
    tracking_leave: bool,
    last_cursor: CursorKind,
    last_wants_focus: bool,
    ignore_cursor: bool,
    last_capture_escape: bool,
    last_esc_attempt: Instant,
    last_hide_capture: Option<bool>,
    last_display_id: String,
    timer_ms: u32,
    dirty: bool,
    full_upload_needed: bool,
    prev_dirty_bottom_phys: u32,
    last_win_pos: (i32, i32),
    pending_file_drag: Option<String>,
}

impl<A: UiApp> WindowHost<A> {
    pub(crate) fn on_settings_closed(&mut self) {
        self.app.on_settings_window_closed();
    }

    fn sync_ex_style(&self) {
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let no_act = WS_EX_NOACTIVATE.0 as isize;
            let trans = WS_EX_TRANSPARENT.0 as isize;
            let mut next = style
                | (WS_EX_LAYERED.0 as isize)
                | (WS_EX_TOPMOST.0 as isize)
                | (WS_EX_TOOLWINDOW.0 as isize);
            if self.last_wants_focus {
                next &= !no_act;
                next &= !trans;
            } else {
                next |= no_act;
                if self.ignore_cursor {
                    next |= trans;
                } else {
                    next &= !trans;
                }
            }
            if next != style {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
            }
        }
    }

    fn scale_and_phys_size(&self) -> (f32, i32, i32, u32, u32) {
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let pw = (wr.right - wr.left).max(1) as u32;
        let ph = (wr.bottom - wr.top).max(1) as u32;
        let scale = window_scale_factor(HwndHandle(self.hwnd.0 as isize)).max(0.5) as f32;
        (scale, wr.left, wr.top, pw, ph)
    }

    fn drain_events(&mut self) -> bool {
        let mut visual_change = false;
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                UiEvent::SetClickThrough(ignore) => {
                    if self.ignore_cursor != ignore {
                        self.ignore_cursor = ignore;
                        self.sync_ex_style();
                    }
                }
                UiEvent::FollowDisplayChanged(mon_id) => {
                    crate::backend::display::sync_notch_window_to_monitor(
                        HwndHandle(self.hwnd.0 as isize),
                        &self.store,
                        Some(&mon_id),
                    );
                    self.full_upload_needed = true;
                    self.dirty = true;
                    visual_change = true;
                }
                other => {
                    if self.app.on_event(other) {
                        self.dirty = true;
                        visual_change = true;
                    }
                }
            }
        }
        visual_change
    }

    fn handle_wake(&mut self) -> bool {
        let changed = self.drain_events();
        if changed || self.dirty {
            self.tick_and_render();
        }
        changed
    }

    fn handle_timer(&mut self) -> bool {
        let changed = self.drain_events();
        if !changed && !self.dirty && self.timer_ms >= 400 {
            let now_ms = (Instant::now() - self.start_time).as_millis() as u64;
            if !self.app.on_idle_tick(now_ms) {
                return false;
            }
        }
        self.tick_and_render();
        changed
    }

    fn tick_and_render(&mut self) {
        let _ = self.drain_events();
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.1);
        self.last_frame = now;
        self.input.now_ms = (now - self.start_time).as_millis() as u64;
        self.input.dt = dt;

        let (scale, win_x, win_y, phys_w, phys_h) = self.scale_and_phys_size();
        self.input.win_x = win_x;
        self.input.win_y = win_y;
        let canvas_w = phys_w as f32 / scale;
        let canvas_h = phys_h as f32 / scale;

        let dib_recreated = self.dib.w != phys_w || self.dib.h != phys_h;
        if !self.dib.ensure(phys_w, phys_h) {
            return;
        }
        if dib_recreated || self.last_win_pos != (win_x, win_y) {
            self.full_upload_needed = true;
            self.prev_dirty_bottom_phys = phys_h;
            self.last_win_pos = (win_x, win_y);
        }

        let pred_bottom_log = self.app.predicted_dirty_bottom(canvas_h).clamp(1.0, canvas_h);
        let cur_bottom_phys = ((pred_bottom_log * scale).ceil() as u32).clamp(1, phys_h);
        let bind_bottom_phys = if self.full_upload_needed {
            phys_h
        } else {
            cur_bottom_phys.max(self.prev_dirty_bottom_phys).min(phys_h)
        };

        if !self
            .d2d
            .begin_frame_region(self.dib.mem_dc, phys_w, bind_bottom_phys, scale)
        {
            return;
        }

        let dir = self
            .app
            .render(&mut self.d2d, &self.input, canvas_w, canvas_h, scale);
        self.d2d.end_frame();

        // Check actual drawn height against our bound strip; if the notch opened on this
        // exact frame (e.g. hover/click), immediately force a full-height repaint once so
        // no pixel below `bind_bottom_phys` can ever clip.
        let actual_max_y = dir
            .interactive_bounds
            .iter()
            .map(|r| r.bottom() + 40.0)
            .fold(0.0f32, f32::max)
            .min(canvas_h);
        let actual_bottom_phys = ((actual_max_y * scale).ceil() as u32).clamp(1, phys_h);
        let final_bind_phys = if actual_bottom_phys > bind_bottom_phys {
            self.full_upload_needed = true;
            if self.d2d.begin_frame_region(self.dib.mem_dc, phys_w, phys_h, scale) {
                let repaint_input = UiInput {
                    left_pressed: false,
                    left_released: false,
                    right_pressed: false,
                    wheel_y: 0.0,
                    wheel_x: 0.0,
                    keys: Vec::new(),
                    chars: Vec::new(),
                    dt: 0.001,
                    ..self.input.clone()
                };
                let _ = self
                    .app
                    .render(&mut self.d2d, &repaint_input, canvas_w, canvas_h, scale);
                self.d2d.end_frame();
            }
            phys_h
        } else {
            bind_bottom_phys
        };

        unsafe {
            let pt_dst = POINT { x: win_x, y: win_y };
            let sz = SIZE {
                cx: phys_w as i32,
                cy: phys_h as i32,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let used_partial = if !self.full_upload_needed && final_bind_phys < phys_h {
                let dirty_rc = RECT {
                    left: 0,
                    top: 0,
                    right: phys_w as i32,
                    bottom: final_bind_phys as i32,
                };
                let info = UPDATELAYEREDWINDOWINFO {
                    cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    hdcDst: HDC::default(),
                    pptDst: &pt_dst,
                    psize: &sz,
                    hdcSrc: self.dib.mem_dc,
                    pptSrc: &pt_src,
                    crKey: COLORREF(0),
                    pblend: &blend,
                    dwFlags: ULW_ALPHA,
                    prcDirty: &dirty_rc,
                };
                UpdateLayeredWindowIndirect(self.hwnd, &info).as_bool()
            } else {
                false
            };
            if !used_partial {
                let _ = UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    Some(&pt_dst),
                    Some(&sz),
                    Some(self.dib.mem_dc),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                self.full_upload_needed = false;
            }
        }
        self.prev_dirty_bottom_phys = cur_bottom_phys.max(actual_bottom_phys).min(phys_h);

        self.apply_directives(dir);

        // Reset transient per-frame input triggers
        self.input.left_pressed = false;
        self.input.left_released = false;
        self.input.right_pressed = false;
        self.input.wheel_y = 0.0;
        self.input.wheel_x = 0.0;
        self.input.keys.clear();
        self.input.chars.clear();
    }

    fn apply_directives(&mut self, dir: FrameDirectives) {
        self.last_cursor = dir.cursor;

        // 1. Update click-through hit regions
        let ct_rects: Vec<click_through::Rect> = dir
            .interactive_bounds
            .iter()
            .map(|r| click_through::Rect {
                x: r.x as f64,
                y: r.y as f64,
                width: r.w as f64,
                height: r.h as f64,
            })
            .collect();
        self.click_through.update_bounds(ct_rects);
        self.click_through.set_notch_open(dir.is_open);

        // 2. Dynamic Escape hotkey capture (reconciled with cooldown on conflict)
        if dir.capture_escape != self.last_capture_escape {
            self.last_capture_escape = dir.capture_escape;
            self.last_esc_attempt = Instant::now();
            self.hotkeys.set_escape_captured(dir.capture_escape);
        } else if dir.capture_escape != self.hotkeys.is_escape_captured()
            && self.last_esc_attempt.elapsed() >= Duration::from_secs(2)
        {
            self.last_esc_attempt = Instant::now();
            self.hotkeys.set_escape_captured(dir.capture_escape);
        }

        // 3. Dynamic WS_EX_NOACTIVATE + click-through toggle synchronized on UI thread
        if dir.wants_focus != self.last_wants_focus {
            self.last_wants_focus = dir.wants_focus;
            self.sync_ex_style();
            if dir.wants_focus {
                capture_paste_target(HwndHandle(self.hwnd.0 as isize));
                unsafe {
                    let _ = SetForegroundWindow(self.hwnd);
                    let _ = SetFocus(Some(self.hwnd));
                }
            }
        }

        // 4. Screenshot display affinity
        let allow_capture = ["SELABAR_ALLOW_CAPTURE", "DESKNOTCH_ALLOW_CAPTURE"]
            .into_iter()
            .any(|k| {
                std::env::var(k)
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false)
            });
        let want_exclude = dir.hide_in_screenshots && !allow_capture;
        if self.last_hide_capture != Some(want_exclude) {
            self.last_hide_capture = Some(want_exclude);
            unsafe {
                let _ = SetWindowDisplayAffinity(
                    self.hwnd,
                    if want_exclude {
                        WDA_EXCLUDEFROMCAPTURE
                    } else {
                        WDA_NONE
                    },
                );
            }
        }

        // 5. Monitor move if target display changed + follow-cursor tracker state
        let follow = matches!(
            dir.target_display_id.as_str(),
            "cursor" | "follow" | "all"
        );
        self.click_through.set_follow_cursor(follow);
        if !dir.target_display_id.is_empty() && dir.target_display_id != self.last_display_id {
            self.last_display_id = dir.target_display_id.clone();
            let handle = HwndHandle(self.hwnd.0 as isize);
            let st = self.store.clone();
            sync_notch_window(handle, &st);
            self.full_upload_needed = true;
        }

        // 6. Adaptive timer cadence (16ms fast springs/voice, 55ms passive equalizer/glow, 250-1000ms idle)
        let desired_ms = if dir.request_redraw {
            16
        } else if dir.frame_interval_ms > 0 {
            dir.frame_interval_ms.clamp(16, 1000)
        } else if dir.is_animating {
            16
        } else if !dir.interactive_bounds.is_empty() && dir.wants_focus {
            250
        } else {
            1000
        };
        self.dirty = dir.request_redraw;
        if desired_ms != self.timer_ms {
            self.timer_ms = desired_ms;
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_RENDER_ID, desired_ms, None);
            }
        }

        if let Some(path) = dir.start_file_drag {
            self.pending_file_drag = Some(path);
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_APP_START_FILE_DRAG, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn run_window<A: UiApp + 'static>(
    app: A,
    rx: Receiver<UiEvent>,
    ui_sender: UiSender,
    click_through: ClickThroughManager,
    hotkeys: HotkeyManager,
    store: StoreManager,
    on_hwnd_ready: impl FnOnce(HwndHandle),
) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst: HINSTANCE = GetModuleHandleW(None)
            .map(|h| HINSTANCE(h.0))
            .unwrap_or_default();

        let class_name: Vec<u16> = "SelaBarOverlayWnd\0".encode_utf16().collect();
        let h_icon = LoadIconW(Some(hinst), PCWSTR(1usize as *const u16)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc::<A>),
            hInstance: hinst,
            hIcon: h_icon,
            hIconSm: h_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let ex_style = WS_EX_LAYERED
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | WS_EX_TRANSPARENT;
        let title: Vec<u16> = "SelaBar\0".encode_utf16().collect();
        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            1920,
            500,
            None,
            None,
            Some(hinst),
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

        let handle = HwndHandle(hwnd.0 as isize);
        ui_sender.set_hwnd(handle);
        sync_notch_window(handle, &store);
        on_hwnd_ready(handle);

        let d2d = D2dEngine::new()?;
        let now = Instant::now();
        let host = Rc::new(RefCell::new(WindowHost {
            hwnd,
            app,
            d2d,
            dib: DibSurface {
                mem_dc: HDC::default(),
                bitmap: HBITMAP::default(),
                old_obj: HGDIOBJ::default(),
                w: 0,
                h: 0,
            },
            rx,
            click_through,
            hotkeys,
            store,
            input: UiInput::default(),
            start_time: now,
            last_frame: now,
            pending_surrogate: None,
            tracking_leave: false,
            last_cursor: CursorKind::Arrow,
            last_wants_focus: false,
            ignore_cursor: true,
            last_capture_escape: false,
            last_esc_attempt: now - Duration::from_secs(5),
            last_hide_capture: None,
            last_display_id: String::new(),
            timer_ms: 16,
            dirty: true,
            full_upload_needed: true,
            prev_dirty_bottom_phys: 0,
            last_win_pos: (i32::MIN, i32::MIN),
            pending_file_drag: None,
        }));

        let settings_host = Rc::new(RefCell::new(
            crate::ui::settings_window::SettingsWindowHost::new(hwnd, Rc::downgrade(&host))?,
        ));
        let bundle = Rc::new(WindowBundle {
            main: host.clone(),
            settings: settings_host.clone(),
        });

        let raw_ptr = Rc::into_raw(bundle.clone());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetTimer(Some(hwnd), TIMER_RENDER_ID, 16, None);
        host.borrow_mut().tick_and_render();
        sync_settings_window(&bundle, false);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_APP_TRAY_QUIT {
                if let Ok(mut sh) = settings_host.try_borrow_mut() {
                    sh.destroy();
                }
                let _ = DestroyWindow(hwnd);
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowBundle<A>;
        if !ptr.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Rc::from_raw(ptr));
        }
    }
    Ok(())
}

struct WindowBundle<A: UiApp + 'static> {
    main: Rc<RefCell<WindowHost<A>>>,
    settings: Rc<RefCell<crate::ui::settings_window::SettingsWindowHost<A>>>,
}

fn sync_settings_window<A: UiApp + 'static>(bundle: &WindowBundle<A>, events_changed: bool) {
    let want_open = bundle
        .main
        .try_borrow_mut()
        .ok()
        .map(|mut h| h.app.take_open_settings_request())
        .unwrap_or(false);
    if want_open {
        crate::ui::settings_window::SettingsWindowHost::show(&bundle.settings);
    } else if events_changed {
        if let Ok(sh) = bundle.settings.try_borrow() {
            sh.invalidate();
        }
    }
}

unsafe fn host_from_hwnd<A: UiApp + 'static>(hwnd: HWND) -> Option<Rc<RefCell<WindowHost<A>>>> {
    bundle_from_hwnd::<A>(hwnd).map(|b| Rc::clone(&b.main))
}

unsafe fn bundle_from_hwnd<A: UiApp + 'static>(hwnd: HWND) -> Option<Rc<WindowBundle<A>>> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowBundle<A>;
    if ptr.is_null() {
        return None;
    }
    let rc = Rc::from_raw(ptr);
    let cloned = Rc::clone(&rc);
    std::mem::forget(rc);
    Some(cloned)
}

unsafe extern "system" fn wnd_proc<A: UiApp + 'static>(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                if rc.try_borrow().map(|h| h.last_wants_focus).unwrap_or(false) {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
            }
            return LRESULT(MA_NOACTIVATE as isize);
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let cursor_kind = host_from_hwnd::<A>(hwnd)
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
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                let Ok(mut h) = rc.try_borrow_mut() else {
                    return LRESULT(0);
                };
                let scale = window_scale_factor(HwndHandle(hwnd.0 as isize)).max(0.5) as f32;
                let lx = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                h.input.mouse_x = lx;
                h.input.mouse_y = ly;
                let first_enter = !h.input.mouse_inside;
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
                let should_render = first_enter
                    || (h.timer_ms > 16 && h.last_frame.elapsed() >= Duration::from_millis(14));
                drop(h);
                if should_render {
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        h.tick_and_render();
                    }
                }
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.tracking_leave = false;
                    h.input.mouse_inside = false;
                    h.tick_and_render();
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if let Some(bundle) = bundle_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = bundle.main.try_borrow_mut() {
                    let scale = window_scale_factor(HwndHandle(hwnd.0 as isize)).max(0.5) as f32;
                    h.input.mouse_x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_inside = true;
                    h.input.left_down = true;
                    h.input.left_pressed = true;
                    h.tick_and_render();
                }
                sync_settings_window(&bundle, false);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(bundle) = bundle_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = bundle.main.try_borrow_mut() {
                    let scale = window_scale_factor(HwndHandle(hwnd.0 as isize)).max(0.5) as f32;
                    h.input.mouse_x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                    h.input.left_down = false;
                    h.input.left_released = true;
                    h.tick_and_render();
                }
                sync_settings_window(&bundle, false);
            }
            return LRESULT(0);
        }
        WM_RBUTTONDOWN => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    let scale = window_scale_factor(HwndHandle(hwnd.0 as isize)).max(0.5) as f32;
                    h.input.mouse_x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                    h.input.mouse_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                    h.input.right_pressed = true;
                    h.tick_and_render();
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.input.wheel_y += delta;
                    h.tick_and_render();
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEHWHEEL => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.input.wheel_x += delta;
                    h.tick_and_render();
                }
            }
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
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
                    h.tick_and_render();
                }
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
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
                    h.tick_and_render();
                }
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) == WA_INACTIVE {
                if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        if h.last_wants_focus && h.app.on_event(UiEvent::OutsideClick) {
                            h.dirty = true;
                            h.tick_and_render();
                        }
                    }
                }
            }
            return LRESULT(0);
        }
        WM_SYSCOMMAND => {
            if (wparam.0 & 0xFFF0) == SC_MINIMIZE as usize {
                return LRESULT(0);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_SIZE => {
            if wparam.0 == SIZE_MINIMIZED as usize || IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                sync_zorder_with_myfinder(HwndHandle(hwnd.0 as isize));
                return LRESULT(0);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_WINDOWPOSCHANGING => {
            if lparam.0 != 0 {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                if (wp.flags & SWP_NOZORDER).0 == 0 && wp.hwndInsertAfter != HWND_NOTOPMOST {
                    wp.hwndInsertAfter = HWND_TOPMOST;
                }
                if !crate::backend::display::is_in_display_sync() && (wp.flags & SWP_NOMOVE).0 == 0 {
                    // Never allow Windows iconic coordinates (-32000, -32000) to move the notch off-screen.
                    if wp.x <= -25000 || wp.y <= -25000 {
                        wp.flags |= SWP_NOMOVE;
                    } else {
                        let target_rc = RECT {
                            left: wp.x,
                            top: wp.y,
                            right: wp.x + wp.cx.max(1),
                            bottom: wp.y + wp.cy.max(1),
                        };
                        if let Some(mon_top) = monitor_top_for_rect(target_rc) {
                            if wp.y > mon_top {
                                wp.y = mon_top;
                            }
                        }
                    }
                }
            }
            return LRESULT(0);
        }
        WM_WINDOWPOSCHANGED => {
            if lparam.0 != 0 && !crate::backend::display::is_in_z_sync() {
                let wp = &*(lparam.0 as *const WINDOWPOS);
                if (wp.flags & SWP_NOZORDER).0 == 0 && wp.hwndInsertAfter != HWND_NOTOPMOST {
                    let now_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    let prev_ms = LAST_Z_NUDGE_MS.load(Ordering::Relaxed);
                    if now_ms.saturating_sub(prev_ms) >= 120
                        && LAST_Z_NUDGE_MS
                            .compare_exchange(prev_ms, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                            .is_ok()
                    {
                        let _ = PostMessageW(
                            Some(hwnd),
                            WM_APP_SYNC_ZORDER,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                if let Ok(st) = rc.try_borrow().map(|h| h.store.clone()) {
                    sync_notch_window(HwndHandle(hwnd.0 as isize), &st);
                }
                let updated_displays = crate::backend::display::get_displays_info();
                if let Ok(mut h) = rc.try_borrow_mut() {
                    let _ = h.app.on_event(UiEvent::DisplaysChanged(updated_displays));
                    h.dirty = true;
                    h.full_upload_needed = true;
                }
            }
            return LRESULT(0);
        }
        WM_APP_SYNC_ZORDER => {
            sync_zorder_with_myfinder(HwndHandle(hwnd.0 as isize));
            return LRESULT(0);
        }
        WM_APP_REVEAL => {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                let st = rc.try_borrow().ok().map(|h| h.store.clone());
                if let Some(st) = st {
                    sync_notch_window(HwndHandle(hwnd.0 as isize), &st);
                }
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.full_upload_needed = true;
                    h.dirty = true;
                    let _ = h.app.on_event(UiEvent::RevealRequested);
                    h.tick_and_render();
                }
            } else {
                sync_zorder_with_myfinder(HwndHandle(hwnd.0 as isize));
            }
            return LRESULT(0);
        }
        WM_APP_START_FILE_DRAG => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                let drag_ctx = if let Ok(mut h) = rc.try_borrow_mut() {
                    let path = h.pending_file_drag.take();
                    let ct = h.click_through.clone();
                    if path.is_some() {
                        h.ignore_cursor = true;
                        h.sync_ex_style();
                    }
                    Some((path, ct))
                } else {
                    None
                };
                if let Some((Some(path), ct)) = drag_ctx {
                    let handle = HwndHandle(hwnd.0 as isize);
                    ct.set_drag_out_active(handle, true);
                    let _ = crate::backend::drop_target::start_file_drag_out(&path);
                    ct.set_drag_out_active(handle, false);
                    if let Ok(mut h) = rc.try_borrow_mut() {
                        h.input.left_down = false;
                        h.input.left_pressed = false;
                        h.input.left_released = false;
                        h.app.on_event(UiEvent::FileDragOutFinished);
                        h.dirty = true;
                        h.tick_and_render();
                    }
                }
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                let suggested = &*(lparam.0 as *const RECT);
                let _ = suggested;
                if let Ok(st) = rc.try_borrow().map(|h| h.store.clone()) {
                    sync_notch_window(HwndHandle(hwnd.0 as isize), &st);
                }
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.full_upload_needed = true;
                    h.tick_and_render();
                }
            }
            return LRESULT(0);
        }
        WM_APP_WAKE => {
            if let Some(bundle) = bundle_from_hwnd::<A>(hwnd) {
                let changed = if let Ok(mut h) = bundle.main.try_borrow_mut() {
                    h.handle_wake()
                } else {
                    false
                };
                sync_settings_window(&bundle, changed);
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            if let Some(bundle) = bundle_from_hwnd::<A>(hwnd) {
                let changed = if let Ok(mut h) = bundle.main.try_borrow_mut() {
                    h.handle_timer()
                } else {
                    false
                };
                sync_settings_window(&bundle, changed);
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            if let Some(bundle) = bundle_from_hwnd::<A>(hwnd) {
                if let Ok(mut sh) = bundle.settings.try_borrow_mut() {
                    sh.destroy();
                }
            }
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            if let Some(rc) = host_from_hwnd::<A>(hwnd) {
                if let Ok(mut h) = rc.try_borrow_mut() {
                    h.app.on_shutdown();
                }
            }
            let _ = KillTimer(Some(hwnd), TIMER_RENDER_ID);
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

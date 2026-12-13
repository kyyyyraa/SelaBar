use crate::backend::display::window_scale_factor;
use crate::events::{HwndHandle, UiEvent, UiSender};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowLongPtrW, GetWindowRect, SetWindowLongPtrW, GWL_EXSTYLE,
    WS_EX_TRANSPARENT,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone)]
pub struct ClickThroughManager {
    bounds: Arc<Mutex<Vec<Rect>>>,
    last_cursor_inside: Arc<AtomicBool>,
    drag_active: Arc<AtomicBool>,
    drag_out_active: Arc<AtomicBool>,
    notch_open: Arc<AtomicBool>,
    follow_cursor: Arc<AtomicBool>,
}

impl ClickThroughManager {
    pub fn new() -> Self {
        Self {
            bounds: Arc::new(Mutex::new(Vec::new())),
            last_cursor_inside: Arc::new(AtomicBool::new(false)),
            drag_active: Arc::new(AtomicBool::new(false)),
            drag_out_active: Arc::new(AtomicBool::new(false)),
            notch_open: Arc::new(AtomicBool::new(false)),
            follow_cursor: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn update_bounds(&self, rects: Vec<Rect>) {
        let mut guard = self.bounds.lock().unwrap_or_else(|e| e.into_inner());
        *guard = rects;
    }

    pub fn set_notch_open(&self, open: bool) {
        self.notch_open.store(open, Ordering::Relaxed);
    }

    pub fn set_follow_cursor(&self, enabled: bool) {
        self.follow_cursor.store(enabled, Ordering::Relaxed);
    }

    pub fn set_drag_active(&self, hwnd: HwndHandle, active: bool) {
        self.drag_active.store(active, Ordering::SeqCst);
        if active {
            self.last_cursor_inside.store(true, Ordering::SeqCst);
            set_ignore_cursor_events(hwnd, false);
        }
    }

    pub fn set_drag_out_active(&self, hwnd: HwndHandle, active: bool) {
        self.drag_out_active.store(active, Ordering::SeqCst);
        crate::backend::drop_target::set_self_dragging(active);
        if active {
            self.last_cursor_inside.store(false, Ordering::SeqCst);
            set_ignore_cursor_events(hwnd, true);
        }
    }

    pub fn start_polling(&self, hwnd: HwndHandle, ui: UiSender) {
        let bounds_clone = Arc::clone(&self.bounds);
        let last_inside_clone = Arc::clone(&self.last_cursor_inside);
        let drag_clone = Arc::clone(&self.drag_active);
        let drag_out_clone = Arc::clone(&self.drag_out_active);
        let open_clone = Arc::clone(&self.notch_open);
        let follow_clone = Arc::clone(&self.follow_cursor);

        std::thread::spawn(move || {
            let mut last_rel_x = -999;
            let mut last_rel_y = -999;
            let mut first_poll = true;
            let mut release_grace = 0u32;
            let mut prev_lmb_down = false;
            let mut pressed_inside = false;
            let mut was_near_band = false;
            let mut sleep_ms: u64 = 100;
            let mut diff_mon: Option<(String, std::time::Instant)> = None;
            let mut last_follow_switch = std::time::Instant::now() - Duration::from_secs(2);

            loop {
                std::thread::sleep(Duration::from_millis(sleep_ms));
                if !hwnd.is_valid() {
                    continue;
                }

                let mut wr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                let ok_rect = unsafe { GetWindowRect(hwnd.0 as HWND, &mut wr) != 0 };
                if !ok_rect {
                    continue;
                }

                let scale = window_scale_factor(hwnd).max(0.5);
                let mut pt = POINT { x: 0, y: 0 };
                let cursor_ok = unsafe { GetCursorPos(&mut pt) != 0 };
                if !cursor_ok {
                    continue;
                }

                let cur_x = pt.x as f64;
                let cur_y = pt.y as f64;
                let win_x = wr.left as f64;
                let win_y = wr.top as f64;
                let win_w_log = ((wr.right - wr.left).max(1) as f64 / scale).round() as i32;
                let win_h_log = ((wr.bottom - wr.top).max(1) as f64 / scale).round() as i32;

                let rel_x = ((cur_x - win_x) / scale).round() as i32;
                let rel_y = ((cur_y - win_y) / scale).round() as i32;

                let is_inside = if drag_out_clone.load(Ordering::SeqCst) {
                    false
                } else if drag_clone.load(Ordering::Relaxed) {
                    true
                } else {
                    let guard = bounds_clone.lock().unwrap_or_else(|e| e.into_inner());
                    guard.iter().any(|r| {
                        let rx = r.x * scale;
                        let ry = r.y * scale;
                        let rw = r.width * scale;
                        let rh = r.height * scale;
                        cur_x >= win_x + rx
                            && cur_x <= win_x + rx + rw
                            && cur_y >= win_y + ry
                            && cur_y <= win_y + ry + rh
                    })
                };

                // Only keep click-through unlocked for clicks that STARTED inside the notch;
                // outside clicks immediately close an unpinned open notch instead of locking hover.
                // While dragging a file OUT of Shelf, keep WS_EX_TRANSPARENT forced on so windows
                // beneath the top 500px overlay (browser forms, Explorer, etc.) receive the drop.
                let drag_out_now = drag_out_clone.load(Ordering::SeqCst);
                let lmb_down = unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0 };
                let effective_inside = if drag_out_now {
                    pressed_inside = false;
                    release_grace = 0;
                    prev_lmb_down = lmb_down;
                    false
                } else {
                    let just_pressed = lmb_down && !prev_lmb_down;
                    if just_pressed {
                        if is_inside {
                            pressed_inside = true;
                            release_grace = 3;
                        } else {
                            pressed_inside = false;
                            release_grace = 0;
                            if open_clone.load(Ordering::Relaxed) {
                                ui.send(UiEvent::OutsideClick);
                            }
                        }
                    } else if lmb_down {
                        if pressed_inside {
                            release_grace = 3;
                        }
                    } else {
                        pressed_inside = false;
                        if release_grace > 0 {
                            release_grace -= 1;
                        }
                    }
                    prev_lmb_down = lmb_down;
                    is_inside || pressed_inside || release_grace > 0
                };

                let was_inside = last_inside_clone.swap(effective_inside, Ordering::SeqCst);
                if first_poll || effective_inside != was_inside {
                    first_poll = false;
                    ui.send(UiEvent::SetClickThrough(!effective_inside));
                }

                // Only wake the UI thread with CursorMoved while the pointer is near the
                // top notch band (or once when exiting it), so mouse motion elsewhere on
                // screen (games, OBS, browser) causes zero overlay redraws.
                let is_open_now = open_clone.load(Ordering::Relaxed);
                let is_dragging_now =
                    drag_clone.load(Ordering::Relaxed) || drag_out_clone.load(Ordering::SeqCst);

                if follow_clone.load(Ordering::Relaxed) && !is_open_now && !is_dragging_now {
                    if let Some((win_mon_id, cursor_mon)) =
                        crate::backend::display::cursor_monitor_if_different(hwnd, pt.x, pt.y)
                    {
                        let now = std::time::Instant::now();
                        let started = match &diff_mon {
                            Some((prev_id, t)) if prev_id == &cursor_mon.id => *t,
                            _ => {
                                diff_mon = Some((cursor_mon.id.clone(), now));
                                now
                            }
                        };
                        let dwell_ms = now.saturating_duration_since(started).as_millis() as u64;
                        if last_follow_switch.elapsed() >= Duration::from_millis(600)
                            && crate::backend::display::should_follow_cursor_switch(
                                &win_mon_id,
                                &cursor_mon,
                                pt.y,
                                dwell_ms,
                                false,
                                false,
                            )
                        {
                            ui.send(UiEvent::FollowDisplayChanged(cursor_mon.id.clone()));
                            last_follow_switch = now;
                            diff_mon = None;
                        }
                    } else {
                        diff_mon = None;
                    }
                } else {
                    diff_mon = None;
                }

                let near_band = effective_inside
                    || (rel_y >= -24
                        && rel_y <= win_h_log + 64
                        && rel_x >= -80
                        && rel_x <= win_w_log + 80);
                sleep_ms = if near_band || is_open_now { 50 } else { 100 };

                if (near_band || was_near_band) && (rel_x != last_rel_x || rel_y != last_rel_y) {
                    last_rel_x = rel_x;
                    last_rel_y = rel_y;
                    ui.send(UiEvent::CursorMoved { x: rel_x, y: rel_y });
                }
                was_near_band = near_band;
            }
        });
    }
}

pub fn set_ignore_cursor_events(hwnd: HwndHandle, ignore: bool) {
    if !hwnd.is_valid() {
        return;
    }
    unsafe {
        let raw = hwnd.0 as HWND;
        let ex = GetWindowLongPtrW(raw, GWL_EXSTYLE);
        let next = if ignore {
            ex | (WS_EX_TRANSPARENT as isize)
        } else {
            ex & !(WS_EX_TRANSPARENT as isize)
        };
        if next != ex {
            SetWindowLongPtrW(raw, GWL_EXSTYLE, next);
        }
    }
}

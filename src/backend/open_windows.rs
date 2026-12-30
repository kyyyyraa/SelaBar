//! Which windows opened, closed or came forward because of an action.
//!
//! Programs often open a second window with the same title as the first (CapCut's tools, for
//! example), so a title alone cannot tell where the agent ended up.

use crate::backend::screen_probe::Area;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, PostMessageW, GWL_EXSTYLE, WM_CLOSE, WS_EX_TRANSPARENT,
};

#[derive(Debug, Clone, PartialEq)]
pub struct OpenWindow {
    pub hwnd: isize,
    pub title: String,
    pub rect: Area,
    pub pid: u32,
}

impl OpenWindow {
    /// A real window, as opposed to a menu, tooltip or shadow.
    pub fn is_main(&self) -> bool {
        !self.title.trim().is_empty() && self.rect.2 >= 280 && self.rect.3 >= 160
    }

    pub fn name(&self) -> String {
        let title: String = self.title.chars().take(50).collect();
        format!("\"{title}\" (0x{:x})", self.hwnd)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Desktop {
    /// Front to back.
    pub windows: Vec<OpenWindow>,
    pub front: isize,
}

impl Desktop {
    pub fn now() -> Self {
        unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
            let mut pid = 0u32;
            let mut cloaked = 0u32;
            let mut r = RECT::default();
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
            if pid == std::process::id()
                || cloaked != 0
                // Overlays that clicks fall through, such as the one from the graphics driver.
                || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0
                || !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || GetWindowRect(hwnd, &mut r).is_err()
                || r.right - r.left < 60
                || r.bottom - r.top < 60
            {
                return BOOL(1);
            }
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
            (*(out.0 as *mut Vec<OpenWindow>)).push(OpenWindow {
                hwnd: hwnd.0 as isize,
                title: String::from_utf16_lossy(&buf[..n]),
                rect: (r.left, r.top, r.right - r.left, r.bottom - r.top),
                pid,
            });
            BOOL(1)
        }
        let _px = crate::backend::screen_ring::PhysicalPixels::enter();
        let mut windows: Vec<OpenWindow> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut windows as *mut _ as isize));
            Self { windows, front: GetForegroundWindow().0 as isize }
        }
    }

    pub fn get(&self, hwnd: isize) -> Option<&OpenWindow> {
        self.windows.iter().find(|w| w.hwnd == hwnd)
    }

    /// The window in front and, while that is a menu or small dialog, the windows of the same program
    /// right behind it. Stops at anything of another program that lies on top.
    pub fn active_rects(&self) -> Vec<Area> {
        let Some(front) = self.get(self.front) else { return Vec::new() };
        let mut out = vec![front.rect];
        if front.is_main() {
            return out;
        }
        let overlap = |a: Area, b: Area| a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3;
        for (i, w) in self.windows.iter().enumerate() {
            let covered = self.windows[..i].iter().any(|o| o.pid != front.pid && overlap(o.rect, w.rect));
            if w.pid == front.pid && w.hwnd != front.hwnd && !covered {
                out.push(w.rect);
            }
        }
        out
    }

    /// Main windows that were not there before.
    pub fn opened_since(&self, before: &Desktop) -> Vec<&OpenWindow> {
        self.windows.iter().filter(|w| w.is_main() && before.get(w.hwnd).is_none()).collect()
    }

    pub fn describe_change(&self, before: &Desktop) -> String {
        let opened = self.opened_since(before);
        let mut out = Vec::new();
        for w in &opened {
            let twin = self.windows.iter().any(|o| o.hwnd != w.hwnd && o.is_main() && o.title == w.title);
            out.push(format!(
                "Jendela BARU terbuka: {}{}. Kalau bukan ini tujuannya, action=\"back\" menutupnya dan kembali.",
                w.name(),
                if twin { ", bukan jendela lama yang judulnya sama" } else { "" }
            ));
        }
        for w in before.windows.iter().filter(|w| w.is_main() && !exists(w.hwnd)) {
            out.push(format!("Jendela {} sudah tertutup.", w.name()));
        }
        if opened.is_empty() {
            let popup = self.windows.iter().any(|w| !w.is_main() && before.get(w.hwnd).is_none());
            if popup {
                out.push("Menu atau popup terbuka.".to_string());
            } else if self.front != before.front {
                if let Some(w) = self.get(self.front).filter(|w| w.is_main()) {
                    out.push(format!("Sekarang di depan: {}.", w.name()));
                }
            }
        }
        out.join(" ")
    }
}

pub fn exists(hwnd: isize) -> bool {
    unsafe { IsWindow(Some(HWND(hwnd as *mut _))).as_bool() && IsWindowVisible(HWND(hwnd as *mut _)).as_bool() }
}

/// Asks the window to close, as its X button does. It may still ask to save.
pub fn ask_to_close(hwnd: isize) -> bool {
    unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(hwnd: isize, title: &str, w: i32, h: i32) -> OpenWindow {
        OpenWindow { hwnd, title: title.into(), rect: (0, 0, w, h), pid: 7 }
    }

    #[test]
    fn a_second_window_with_the_same_title_is_named_as_new() {
        // Handles this high never exist, so "closed" is decided by the lists alone.
        let before = Desktop { windows: vec![win(0x3e00ba, "CapCut", 1900, 1100)], front: 0x3e00ba };
        let after = Desktop {
            windows: vec![win(0x640ae4, "CapCut", 1900, 1100), win(0x3e00ba, "CapCut", 1900, 1100)],
            front: 0x640ae4,
        };
        let s = after.describe_change(&before);
        assert!(s.contains("Jendela BARU") && s.contains("0x640ae4") && s.contains("judulnya sama") && s.contains("back"), "{s}");
    }

    #[test]
    fn a_context_menu_is_not_called_a_window() {
        let base = vec![win(0x7ffffff1, "CapCut", 1900, 1100)];
        let mut with_menu = base.clone();
        with_menu.insert(0, win(0x7ffffff2, "", 180, 240));
        let before = Desktop { windows: base, front: 0x7ffffff1 };
        let after = Desktop { windows: with_menu, front: 0x7ffffff2 };
        assert!(after.opened_since(&before).is_empty());
        assert!(after.describe_change(&before).contains("Menu atau popup terbuka."));
        // Private mode may show the menu's own program, but not a chat window lying over it.
        assert_eq!(after.active_rects().len(), 2);
        let mut chat = after.clone();
        chat.windows.insert(1, OpenWindow { pid: 9, ..win(0x7ffffff3, "Chat", 400, 400) });
        assert_eq!(chat.active_rects(), [(0, 0, 180, 240)]);
    }
}

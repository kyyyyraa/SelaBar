//! Notices when the person at the computer uses the mouse while the agent is working.
//!
//! A low-level hook sees every mouse event and whether a program sent it, so the agent's own moves
//! are never mistaken for the user's. The hook only exists while somebody holds a [`Listening`].

use crate::backend::ui_auto::SELABAR_SYNTHETIC_INPUT_TAG;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, GetWindowThreadProcessId, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WindowFromPoint, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT,
    WM_RBUTTONDOWN, WM_XBUTTONDOWN,
};

/// Travel in one movement that counts as "I want the mouse". A nudged desk stays below it.
const DELIBERATE_PX: i32 = 60;
/// Travel that is enough to hold back a click that is about to happen.
const NUDGE_PX: i32 = 10;
/// A pause this long starts a new movement.
const MOVE_GAP_MS: u64 = 300;

/// Tests cannot move a real mouse, so they send events with this tag instead.
#[cfg(test)]
pub(crate) const TEST_USER_TAG: usize = 0x5E1A_7E57;

#[derive(Default)]
struct Movement {
    at: (i32, i32),
    when: u64,
    travel: i32,
}

impl Movement {
    fn moved(&mut self, to: (i32, i32), now: u64) -> i32 {
        if self.when == 0 || now.saturating_sub(self.when) > MOVE_GAP_MS {
            self.travel = 0;
        }
        if self.when != 0 {
            self.travel += (to.0 - self.at.0).abs().max((to.1 - self.at.1).abs());
        }
        self.at = to;
        self.when = now;
        self.travel
    }

    /// The agent moved the cursor: the next real event starts from there.
    fn carried(&mut self, to: (i32, i32)) {
        self.at = to;
    }
}

static MOVEMENT: Mutex<Movement> = Mutex::new(Movement { at: (0, 0), when: 0, travel: 0 });
/// Milliseconds since [`now_ms`] started counting; 0 means never.
static NUDGED: AtomicU64 = AtomicU64::new(0);
static MOVED: AtomicU64 = AtomicU64::new(0);
static USED: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

fn movement() -> std::sync::MutexGuard<'static, Movement> {
    MOVEMENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// The mouse was moved on purpose since the last [`reset`].
pub fn moved() -> bool {
    MOVED.load(Ordering::Relaxed) != 0
}

/// Something was clicked or scrolled since the last [`reset`].
pub fn used() -> bool {
    USED.load(Ordering::Relaxed) != 0
}

pub fn idle_ms() -> u64 {
    let last = [&NUDGED, &MOVED, &USED].iter().map(|a| a.load(Ordering::Relaxed)).max().unwrap_or(0);
    if last == 0 {
        u64::MAX
    } else {
        now_ms().saturating_sub(last)
    }
}

/// The mouse is in the user's hand right now.
pub fn moving_now() -> bool {
    idle_ms() < 250
}

pub fn reset() {
    *movement() = Movement::default();
    for a in [&NUDGED, &MOVED, &USED] {
        a.store(0, Ordering::Relaxed);
    }
}

fn sent_by_program(flags: u32, tag: usize) -> bool {
    #[cfg(test)]
    if tag == TEST_USER_TAG {
        return false;
    }
    tag == SELABAR_SYNTHETIC_INPUT_TAG || flags & LLMHF_INJECTED != 0
}

/// Whether SelaBar itself is drawn at this point. See-through parts of its windows do not count.
pub fn over_own_window(x: i32, y: i32) -> bool {
    let _px = crate::backend::screen_ring::PhysicalPixels::enter();
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(WindowFromPoint(POINT { x, y }), Some(&mut pid)) };
    pid == std::process::id()
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam.0 != 0 {
        let ev = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let at = (ev.pt.x, ev.pt.y);
        if sent_by_program(ev.flags, ev.dwExtraInfo) {
            movement().carried(at);
        } else {
            match wparam.0 as u32 {
                WM_MOUSEMOVE => {
                    let now = now_ms();
                    let travel = movement().moved(at, now);
                    if travel >= NUDGE_PX {
                        NUDGED.store(now, Ordering::Relaxed);
                    }
                    if travel >= DELIBERATE_PX {
                        MOVED.store(now, Ordering::Relaxed);
                    }
                }
                // Pressing "Lanjut" or a button in the notch is not work in another app.
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
                    if over_own_window(at.0, at.1) => {}
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL => USED.store(now_ms(), Ordering::Relaxed),
                _ => {}
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

struct Hook {
    holders: usize,
    thread: u32,
}

static HOOK: Mutex<Hook> = Mutex::new(Hook { holders: 0, thread: 0 });

/// Keeps the hook installed until dropped.
pub struct Listening(());

pub fn listen() -> Listening {
    let mut hook = HOOK.lock().unwrap_or_else(|e| e.into_inner());
    hook.holders += 1;
    if hook.holders == 1 {
        reset();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("selabar-user-input".into()).spawn(move || unsafe {
            let installed = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0);
            let _ = tx.send(windows::Win32::System::Threading::GetCurrentThreadId());
            let Ok(handle) = installed else {
                crate::backend::logfile::append("[takeover] pemantau mouse tidak bisa dipasang");
                return;
            };
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
            let _ = UnhookWindowsHookEx(handle);
        });
        hook.thread = spawned.ok().and_then(|_| rx.recv().ok()).unwrap_or(0);
    }
    Listening(())
}

impl Drop for Listening {
    fn drop(&mut self) {
        let mut hook = HOOK.lock().unwrap_or_else(|e| e.into_inner());
        hook.holders = hook.holders.saturating_sub(1);
        if hook.holders == 0 && hook.thread != 0 {
            unsafe {
                let _ = PostThreadMessageW(hook.thread, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            hook.thread = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nudge_is_not_a_takeover_but_a_real_move_is() {
        let mut m = Movement::default();
        assert_eq!(m.moved((500, 500), 1000), 0);
        assert!(m.moved((504, 501), 1010) < NUDGE_PX);
        // Small shakes far apart never add up.
        for i in 0..20 {
            assert!(m.moved((504 + i % 2 * 4, 501), 2000 + i as u64 * 400) < NUDGE_PX);
        }
        let mut travel = 0;
        for i in 0..8 {
            travel = m.moved((500 + i * 12, 500), 20_000 + i as u64 * 10);
        }
        assert!(travel >= DELIBERATE_PX, "{travel}");
    }

    #[test]
    fn the_agents_own_jump_is_not_counted_as_the_users_travel() {
        let mut m = Movement::default();
        m.moved((100, 100), 1000);
        m.carried((1500, 900));
        assert!(m.moved((1502, 900), 1050) < NUDGE_PX);
        assert!(sent_by_program(LLMHF_INJECTED, 0) && sent_by_program(0, SELABAR_SYNTHETIC_INPUT_TAG));
        assert!(!sent_by_program(0, 0) && !sent_by_program(LLMHF_INJECTED, TEST_USER_TAG));
    }
}

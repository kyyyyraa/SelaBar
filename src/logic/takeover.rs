//! Hands the mouse back to the user the moment they reach for it.
//!
//! The model thinks for seconds between two actions, and that is when most people grab the mouse.
//! So the watch runs for the whole task, not just around a click.

use crate::backend::{user_input, BackendServices};
use crate::ui::guide_overlay::AiPointerState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The user only moved the mouse and let go: carry on after this long.
const RESUME_IDLE_MS: u64 = 3_000;
/// The user is working in an app. Wait for "Lanjut", but not forever.
const GIVE_UP_IDLE_MS: u64 = 60_000;

pub(crate) const STOPPED_TEXT: &str = "Oke, saya berhenti dulu karena mouse-nya kamu pakai. Bilang lanjut kalau mau diteruskan.";
pub(crate) const SCREEN_MAY_DIFFER: &str = "Aksi ini belum dijalankan: pengguna baru saja memakai mouse, jadi layar mungkin sudah berubah. Baca screenshot terbaru dulu, lalu lanjutkan dari kondisi sekarang.";

static PAUSED: AtomicBool = AtomicBool::new(false);
static STOPPED: AtomicBool = AtomicBool::new(false);
static WORKED: AtomicBool = AtomicBool::new(false);

struct Shift {
    holders: usize,
    alive: Option<Arc<AtomicBool>>,
}

static SHIFT: Mutex<Shift> = Mutex::new(Shift { holders: 0, alive: None });

/// Held while the agent may use the mouse.
pub(crate) struct Takeover(#[allow(dead_code)] user_input::Listening);

pub(crate) fn watch(svc: &BackendServices) -> Takeover {
    let listening = user_input::listen();
    let mut shift = SHIFT.lock().unwrap_or_else(|e| e.into_inner());
    shift.holders += 1;
    if shift.holders == 1 {
        STOPPED.store(false, Ordering::SeqCst);
        WORKED.store(false, Ordering::SeqCst);
        PAUSED.store(false, Ordering::SeqCst);
        let alive = Arc::new(AtomicBool::new(true));
        shift.alive = Some(Arc::clone(&alive));
        svc.rt.spawn(supervise(svc.clone(), alive));
    }
    Takeover(listening)
}

impl Drop for Takeover {
    fn drop(&mut self) {
        let mut shift = SHIFT.lock().unwrap_or_else(|e| e.into_inner());
        shift.holders = shift.holders.saturating_sub(1);
        if shift.holders == 0 {
            if let Some(alive) = shift.alive.take() {
                alive.store(false, Ordering::SeqCst);
            }
        }
    }
}

pub(crate) fn paused() -> bool {
    PAUSED.load(Ordering::SeqCst)
}

pub(crate) fn stopped() -> bool {
    STOPPED.load(Ordering::SeqCst)
}

/// Returns once the mouse is free. `Ok(true)`: the user clicked or scrolled in the meantime, so what
/// the model last saw may be out of date.
pub(crate) async fn wait(cancel: Option<&Arc<AtomicBool>>) -> Result<bool, String> {
    while paused() || (user_input::moving_now() && !stopped()) {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("Dihentikan.".to_string());
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    if stopped() {
        return Err(STOPPED_TEXT.to_string());
    }
    Ok(WORKED.swap(false, Ordering::SeqCst))
}

/// A question is on screen, so moving the mouse to answer it is expected.
fn answering(svc: &BackendServices) -> bool {
    svc.approval.any_pending() || matches!(svc.guide_overlay.pointer_state(), AiPointerState::Confirming { .. })
}

async fn supervise(svc: BackendServices, alive: Arc<AtomicBool>) {
    let mut answered: Option<std::time::Instant> = None;
    while alive.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(40)).await;
        if answering(&svc) {
            answered = Some(std::time::Instant::now());
        }
        // The mouse also moves away again after the answer.
        if answered.is_some_and(|t| t.elapsed() < Duration::from_millis(1_200)) {
            user_input::reset();
            continue;
        }
        if !user_input::moved() && !user_input::used() {
            continue;
        }
        PAUSED.store(true, Ordering::SeqCst);
        crate::backend::logfile::append("[takeover] mouse dipakai pengguna, agen dijeda");
        let at = crate::backend::input::cursor_pos();
        svc.guide_overlay.ensure_window_started(svc.ui.clone());
        let mut answer = svc.guide_overlay.set_pointer_paused(at.0, at.1, "Dijeda · Mouse kamu pakai");
        let mut worked = user_input::used();
        let go_on = loop {
            tokio::select! {
                r = &mut answer => break r.unwrap_or(false),
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
            if !alive.load(Ordering::SeqCst) {
                break true;
            }
            worked |= user_input::used();
            let idle = user_input::idle_ms();
            if !worked && idle >= RESUME_IDLE_MS {
                break true;
            }
            if worked && idle >= GIVE_UP_IDLE_MS {
                break false;
            }
        };
        svc.guide_overlay.resolve_pending_confirm(go_on);
        crate::backend::logfile::append(&format!("[takeover] lanjut={go_on} pengguna_mengklik={worked}"));
        WORKED.fetch_or(worked, Ordering::SeqCst);
        if !go_on {
            STOPPED.store(true, Ordering::SeqCst);
        }
        user_input::reset();
        PAUSED.store(false, Ordering::SeqCst);
        if !go_on {
            break;
        }
    }
}

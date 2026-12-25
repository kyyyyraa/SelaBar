pub mod agent_hooks;
pub mod ai_usage;
pub mod approval_gate;
pub mod audio_out;
pub mod bridge_server;
pub mod click_through;
pub mod clipboard;
pub mod crypto;
pub mod dexter;
pub mod display;
pub mod drop_target;
pub mod gcal;
pub mod installer;
pub mod integrations;
pub mod logfile;
pub mod lrc;
pub mod notif;
pub mod ocr;
pub mod phone_share;
pub mod pipe_server;
pub mod privacy;
pub mod rates;
pub mod screen_ring;
pub mod screenshot;
pub mod smtc;
pub mod store;
pub mod system;
pub mod translate;
pub mod ui_auto;
pub mod updater;
pub mod web;
pub mod win;
pub mod window_watcher;

use crate::events::UiSender;
use crate::voice::VoiceManager;
use approval_gate::ApprovalGate;
use click_through::ClickThroughManager;
use ocr::WinRtOcr;
use pipe_server::PipeServerManager;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use store::StoreManager;
use window_watcher::WindowWatcher;

#[derive(Default)]
pub struct AskRunController {
    active_run_id: AtomicU64,
    running: AtomicBool,
    cancel_flag: Mutex<Option<Arc<AtomicBool>>>,
    abort_handle: Mutex<Option<tokio::task::AbortHandle>>,
    pending_approval_id: Mutex<Option<String>>,
}

impl AskRunController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start_run(
        &self,
        run_id: u64,
        approval: &ApprovalGate,
        pipe: &PipeServerManager,
    ) -> Arc<AtomicBool> {
        self.cancel_active(approval, pipe);
        self.active_run_id.store(run_id, Ordering::SeqCst);
        self.running.store(true, Ordering::SeqCst);
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = self.cancel_flag.lock() {
            *g = Some(Arc::clone(&flag));
        }
        flag
    }

    pub fn attach_abort(&self, run_id: u64, handle: tokio::task::AbortHandle) {
        if self.active_run_id.load(Ordering::SeqCst) == run_id {
            if let Ok(mut g) = self.abort_handle.lock() {
                *g = Some(handle);
            }
            // Re-check in case cancel_active raced between initial check and mutex lock
            if self.active_run_id.load(Ordering::SeqCst) != run_id {
                if let Ok(mut g) = self.abort_handle.lock() {
                    if let Some(h) = g.take() {
                        h.abort();
                    }
                }
            }
        } else {
            handle.abort();
        }
    }

    pub fn set_pending_approval(&self, id: Option<String>) {
        if let Ok(mut g) = self.pending_approval_id.lock() {
            *g = id;
        }
    }

    pub fn cancel_active(&self, approval: &ApprovalGate, pipe: &PipeServerManager) {
        self.running.store(false, Ordering::SeqCst);
        self.active_run_id.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut g) = self.cancel_flag.lock() {
            if let Some(flag) = g.take() {
                flag.store(true, Ordering::SeqCst);
            }
        }
        if let Ok(mut g) = self.abort_handle.lock() {
            if let Some(handle) = g.take() {
                handle.abort();
            }
        }
        if let Ok(mut g) = self.pending_approval_id.lock() {
            if let Some(id) = g.take() {
                if !approval.respond(&id, "deny") {
                    pipe.respond(&id, "deny");
                }
            }
        }
    }

    pub fn finish_run(&self, run_id: u64) {
        if self.active_run_id.load(Ordering::SeqCst) == run_id {
            self.running.store(false, Ordering::SeqCst);
            if let Ok(mut g) = self.cancel_flag.lock() {
                *g = None;
            }
            if let Ok(mut g) = self.abort_handle.lock() {
                *g = None;
            }
            if let Ok(mut g) = self.pending_approval_id.lock() {
                *g = None;
            }
        }
    }

    pub fn active_run_id(&self) -> u64 {
        self.active_run_id.load(Ordering::SeqCst)
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

#[derive(Clone)]
pub struct BackendServices {
    pub store: StoreManager,
    pub click_through: ClickThroughManager,
    pub pipe: PipeServerManager,
    pub window_watcher: WindowWatcher,
    pub approval: ApprovalGate,
    pub ask_ctrl: Arc<AskRunController>,
    pub convo_ctrl: Arc<AskRunController>,
    pub ocr: Option<Arc<WinRtOcr>>,
    pub voice: Arc<VoiceManager>,
    pub rt: tokio::runtime::Handle,
    pub ui: UiSender,
    pub bridge: Arc<bridge_server::BridgeServerController>,
    pub phone_share: Arc<phone_share::PhoneShareController>,
    pub screen_ring: Arc<screen_ring::ScreenRingService>,
    pub dexter: Arc<dexter::DexterManager>,
    pub guide_overlay: Arc<crate::ui::guide_overlay::GuideOverlayController>,
    pub realtime_live: Arc<crate::voice::realtime_live::RealtimeLiveController>,
}

impl BackendServices {
    /// Atomically stops ALL active voice pipelines: Realtime Duplex (Gemini Live / OpenAI Realtime),
    /// Local Whisper/TTS recording/playback, and any active screen-ring session.
    pub fn stop_all_voice(&self) {
        self.realtime_live.stop();
        self.voice.cancel_all_voice();
        self.screen_ring.stop_session();
    }
}

#[cfg(test)]
mod tests {
    use super::AskRunController;
    use crate::backend::approval_gate::ApprovalGate;
    use crate::backend::pipe_server::PipeServerManager;
    use std::sync::atomic::Ordering;

    #[test]
    fn ask_run_controller_cancels_flag_and_denies_approval() {
        let ctrl = AskRunController::new();
        let approval = ApprovalGate::new();
        let pipe = PipeServerManager::new();

        let flag1 = ctrl.start_run(10, &approval, &pipe);
        assert!(!flag1.load(Ordering::SeqCst));
        assert_eq!(ctrl.active_run_id(), 10);

        let (aid, mut rx) = approval.register();
        ctrl.set_pending_approval(Some(aid));

        ctrl.cancel_active(&approval, &pipe);
        assert!(flag1.load(Ordering::SeqCst));
        assert_ne!(ctrl.active_run_id(), 10);
        assert_eq!(rx.try_recv(), Ok(false));

        let flag2 = ctrl.start_run(11, &approval, &pipe);
        assert!(!flag2.load(Ordering::SeqCst));
        assert_eq!(ctrl.active_run_id(), 11);
        assert!(ctrl.is_running());
        // Stale run_id cannot clear an active run
        ctrl.finish_run(10);
        assert!(ctrl.is_running());
        ctrl.finish_run(11);
        assert_eq!(ctrl.active_run_id(), 11);
        assert!(!ctrl.is_running());
    }

    #[test]
    fn ask_run_controller_is_running_false_initially_and_after_cancel() {
        let ctrl = AskRunController::new();
        let approval = ApprovalGate::new();
        let pipe = PipeServerManager::new();
        assert!(!ctrl.is_running());

        let flag = ctrl.start_run(42, &approval, &pipe);
        assert!(ctrl.is_running());
        ctrl.cancel_active(&approval, &pipe);
        assert!(!ctrl.is_running());
        assert!(flag.load(Ordering::SeqCst));
        // Even though active_run_id is non-zero after cancel, is_running remains false
        assert_ne!(ctrl.active_run_id(), 0);
        assert!(!ctrl.is_running());
    }
}

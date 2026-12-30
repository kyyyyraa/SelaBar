use crate::backend::ui_auto::{
    answer_agy_question_via_uia, check_agy_conversation_in_foreground, classify_agy_surface,
    decide_agy_question_mode, AgyQuestionMode, AgySurface,
};
use crate::events::{ApprovalRequest, MirrorCardStatus, UiEvent, UiSender};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::sync::oneshot;

const MAX_PIPE_LINE_BYTES: u64 = 64 * 1024;
const DEFAULT_DECISION_TIMEOUT_SECS: u64 = 112;
const DEFAULT_MIRROR_POST_WAIT_SECS: u64 = 5;
const FOREGROUND_POLL_MS: u64 = 600;
static NEXT_PIPE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_WAITER_TOKEN: AtomicU64 = AtomicU64::new(1);

pub const PIPE_NAME: &str = r"\\.\pipe\selabar-ai";
pub const LEGACY_PIPE_NAME: &str = r"\\.\pipe\desknotch-ai";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipeReply {
    pub decision: String,
    pub selected: Option<String>,
    pub selected_label: Option<String>,
}

impl PipeReply {
    pub fn simple(decision: &str) -> Self {
        Self {
            decision: decision.to_string(),
            selected: None,
            selected_label: None,
        }
    }

    pub fn option(selected_id: &str, selected_label: &str) -> Self {
        Self {
            decision: "select".to_string(),
            selected: Some(selected_id.to_string()),
            selected_label: Some(selected_label.to_string()),
        }
    }

    pub fn to_json_line(&self) -> String {
        let mut obj = serde_json::json!({ "decision": self.decision });
        if let Some(m) = obj.as_object_mut() {
            if let Some(ref sel) = self.selected {
                m.insert("selected".to_string(), serde_json::Value::String(sel.clone()));
            }
            if let Some(ref lbl) = self.selected_label {
                m.insert(
                    "selectedLabel".to_string(),
                    serde_json::Value::String(lbl.clone()),
                );
                m.insert("answer".to_string(), serde_json::Value::String(lbl.clone()));
            }
        }
        let mut s = obj.to_string();
        s.push('\n');
        s
    }
}

struct PendingEntry {
    conversation_id: String,
    req: ApprovalRequest,
    waiters: Vec<(u64, oneshot::Sender<PipeReply>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MirrorSubmitState {
    Idle,
    Sending,
    SubmittedWaitingPost,
    FallbackToApp,
}

struct MirrorEntry {
    conversation_id: String,
    hwnd: isize,
    surface: AgySurface,
    req: ApprovalRequest,
    submit_state: MirrorSubmitState,
    dismissed_tx: Option<oneshot::Sender<()>>,
    created_at: Instant,
}

#[derive(Clone)]
struct MirrorSnapshot {
    hwnd: isize,
    surface: AgySurface,
    req: ApprovalRequest,
}

#[derive(Clone)]
pub struct PipeServerManager {
    pending: Arc<Mutex<HashMap<String, PendingEntry>>>,
    mirrors: Arc<Mutex<HashMap<String, MirrorEntry>>>,
    decision_timeout: Duration,
    mirror_post_wait: Duration,
    enable_foreground_mirror: bool,
}

impl PipeServerManager {
    pub fn new() -> Self {
        Self::with_config(Duration::from_secs(DEFAULT_DECISION_TIMEOUT_SECS), true)
    }

    pub fn with_config(decision_timeout: Duration, enable_foreground_mirror: bool) -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
            mirrors: Arc::new(Mutex::new(HashMap::new())),
            decision_timeout,
            mirror_post_wait: Duration::from_secs(DEFAULT_MIRROR_POST_WAIT_SECS),
            enable_foreground_mirror,
        }
    }

    #[cfg(test)]
    fn with_mirror_post_wait(mut self, wait: Duration) -> Self {
        self.mirror_post_wait = wait;
        self
    }

    fn send_reply_to_all(&self, id: &str, reply: PipeReply) -> bool {
        let entry = {
            let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(id)
        };
        if let Some(entry) = entry {
            let mut delivered = false;
            for (_, tx) in entry.waiters {
                if tx.send(reply.clone()).is_ok() {
                    delivered = true;
                }
            }
            delivered
        } else {
            false
        }
    }

    pub fn respond(&self, id: &str, decision: &str) -> bool {
        self.send_reply_to_all(id, PipeReply::simple(decision))
    }

    pub fn respond_option(&self, id: &str, selected_id: &str, selected_label: &str) -> bool {
        self.send_reply_to_all(id, PipeReply::option(selected_id, selected_label))
    }

    pub fn has_pending(&self, id: &str) -> bool {
        self.pending
            .lock()
            .map(|g| g.get(id).is_some_and(|e| !e.waiters.is_empty()))
            .unwrap_or(false)
    }

    pub fn is_mirror_active(&self, id: &str) -> bool {
        self.mirrors
            .lock()
            .map(|g| g.contains_key(id))
            .unwrap_or(false)
    }

    pub fn dismiss_mirror(&self, id: &str) -> bool {
        let removed = {
            let mut guard = self.mirrors.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(id)
        };
        if let Some(mut entry) = removed {
            if let Some(tx) = entry.dismissed_tx.take() {
                let _ = tx.send(());
            }
            true
        } else {
            false
        }
    }

    /// Dismisses matching pending hooks and/or active mirror cards by `id` or `conversation_id`.
    /// Pending hooks receive `dismiss` (never a fake `deny`) so the host fails open cleanly.
    pub fn dismiss_matching(&self, id: &str, conversation_id: &str, ui: &UiSender) -> Vec<String> {
        let id = id.trim();
        let conv = conversation_id.trim();
        let mut dismissed_ids: Vec<String> = Vec::new();
        let mut removed_waiters: Vec<oneshot::Sender<PipeReply>> = Vec::new();
        let mut removed_mirror_notifiers: Vec<oneshot::Sender<()>> = Vec::new();

        {
            let mut pguard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if !id.is_empty() {
                if let Some(entry) = pguard.remove(id) {
                    dismissed_ids.push(id.to_string());
                    removed_waiters.extend(entry.waiters.into_iter().map(|(_, tx)| tx));
                }
            } else if !conv.is_empty() {
                let keys: Vec<String> = pguard
                    .iter()
                    .filter(|(_, e)| !e.conversation_id.is_empty() && e.conversation_id == conv)
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in keys {
                    if let Some(entry) = pguard.remove(&k) {
                        dismissed_ids.push(k);
                        removed_waiters.extend(entry.waiters.into_iter().map(|(_, tx)| tx));
                    }
                }
            }
        }

        for tx in removed_waiters {
            let _ = tx.send(PipeReply::simple("dismiss"));
        }

        {
            let mut mguard = self.mirrors.lock().unwrap_or_else(|e| e.into_inner());
            if !id.is_empty() {
                if let Some(mut entry) = mguard.remove(id) {
                    if let Some(tx) = entry.dismissed_tx.take() {
                        removed_mirror_notifiers.push(tx);
                    }
                    if !dismissed_ids.iter().any(|x| x == id) {
                        dismissed_ids.push(id.to_string());
                    }
                }
            } else if !conv.is_empty() {
                let keys: Vec<String> = mguard
                    .iter()
                    .filter(|(_, e)| !e.conversation_id.is_empty() && e.conversation_id == conv)
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in keys {
                    if let Some(mut entry) = mguard.remove(&k) {
                        if let Some(tx) = entry.dismissed_tx.take() {
                            removed_mirror_notifiers.push(tx);
                        }
                    }
                    if !dismissed_ids.iter().any(|x| x == &k) {
                        dismissed_ids.push(k);
                    }
                }
            }
        }

        for tx in removed_mirror_notifiers {
            let _ = tx.send(());
        }

        if !id.is_empty() {
            ui.send(UiEvent::AiApprovalDismissed { id: id.to_string() });
        } else {
            for did in &dismissed_ids {
                ui.send(UiEvent::AiApprovalDismissed { id: did.clone() });
            }
            if !conv.is_empty() {
                ui.send(UiEvent::AiConversationDismissed {
                    conversation_id: conv.to_string(),
                });
            }
        }

        dismissed_ids
    }

    /// Promotes a currently waiting Antigravity hook to mirror mode (releases all hook waiters
    /// with `allow` so Antigravity shows its native question UI while keeping the notch card mirrored).
    fn promote_to_mirror(&self, id: &str, hwnd: isize, surface: AgySurface, ui: &UiSender) -> bool {
        let entry = {
            let mut pguard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            pguard.remove(id)
        };
        let Some(entry) = entry else {
            return false;
        };

        let mut mirror_req = entry.req.clone();
        mirror_req.mirror_mode = true;
        {
            let mut mguard = self.mirrors.lock().unwrap_or_else(|e| e.into_inner());
            mguard.insert(
                id.to_string(),
                MirrorEntry {
                    conversation_id: entry.conversation_id.clone(),
                    hwnd,
                    surface,
                    req: mirror_req,
                    submit_state: MirrorSubmitState::Idle,
                    dismissed_tx: None,
                    created_at: Instant::now(),
                },
            );
        }

        for (_, tx) in entry.waiters {
            let _ = tx.send(PipeReply::simple("allow"));
        }
        ui.send(UiEvent::AiApprovalPromotedToMirror { id: id.to_string() });
        true
    }

    /// Answers an active Antigravity mirror card via UI Automation (never mouse/typing).
    /// - Returns `false` and does nothing if the card was already finished elsewhere (late click).
    /// - Never sends twice (locked once `Sending`, `SubmittedWaitingPost`, or `FallbackToApp`).
    /// - Keeps `"Sending to Antigravity..."` until `PostToolUse` closes the card; if `PostToolUse`
    ///   does not arrive within 5 seconds, switches to `"Answer in the Antigravity app"`.
    pub fn answer_mirror_option(
        &self,
        rt: &tokio::runtime::Handle,
        ui: UiSender,
        id: &str,
        opt_id: &str,
        opt_label: &str,
        opt_idx_1based: usize,
    ) -> bool {
        let opt_id_s = opt_id.to_string();
        let opt_label_s = opt_label.to_string();
        self.answer_mirror_option_with_runner(rt, ui, id, move |snap, mirrors, id_s| {
            let mut last_err = String::new();
            // Brief retry window (up to 4 attempts x 300ms) in case Antigravity just received
            // `allow` and is finishing rendering the native question card.
            for attempt in 0..4 {
                let still_active = mirrors
                    .lock()
                    .map(|g| g.contains_key(id_s))
                    .unwrap_or(false);
                if !still_active {
                    return Ok(());
                }
                match answer_agy_question_via_uia(
                    snap.hwnd,
                    snap.surface,
                    &snap.req.title,
                    &opt_label_s,
                    &opt_id_s,
                    opt_idx_1based,
                ) {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        last_err = e;
                        if attempt < 3 {
                            std::thread::sleep(Duration::from_millis(300));
                        }
                    }
                }
            }
            Err(last_err)
        })
    }

    fn answer_mirror_option_with_runner<F>(
        &self,
        rt: &tokio::runtime::Handle,
        ui: UiSender,
        id: &str,
        runner: F,
    ) -> bool
    where
        F: FnOnce(MirrorSnapshot, &Arc<Mutex<HashMap<String, MirrorEntry>>>, &str) -> Result<(), String>
            + Send
            + 'static,
    {
        let (snapshot, dismiss_rx) = {
            let mut mguard = self.mirrors.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = mguard.get_mut(id) else {
                return false;
            };
            // Never submit a second time or submit multi-select / multi-question partially.
            if entry.submit_state != MirrorSubmitState::Idle
                || entry.req.multi_select
                || entry.req.question_count > 1
            {
                return true;
            }
            entry.submit_state = MirrorSubmitState::Sending;
            let (tx, rx) = oneshot::channel::<()>();
            entry.dismissed_tx = Some(tx);
            (
                MirrorSnapshot {
                    hwnd: entry.hwnd,
                    surface: entry.surface,
                    req: entry.req.clone(),
                },
                rx,
            )
        };

        let id_s = id.to_string();
        let mirrors = Arc::clone(&self.mirrors);
        let post_wait = self.mirror_post_wait;

        ui.send(UiEvent::AiApprovalMirrorStatus {
            id: id_s.clone(),
            status: MirrorCardStatus::SendingToAntigravity,
        });

        rt.spawn(async move {
            let mirrors_bg = Arc::clone(&mirrors);
            let id_bg = id_s.clone();
            let uia_res = tokio::task::spawn_blocking(move || runner(snapshot, &mirrors_bg, &id_bg))
                .await
                .unwrap_or_else(|e| Err(format!("UIA task join error: {e}")));

            match uia_res {
                Ok(()) => {
                    // Do NOT dismiss the card just because UIA Select/Invoke returned Ok.
                    // Wait up to 5s for PostToolUse / Stop to confirm completion.
                    let still_active = if let Ok(mut g) = mirrors.lock() {
                        if let Some(entry) = g.get_mut(&id_s) {
                            entry.submit_state = MirrorSubmitState::SubmittedWaitingPost;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if !still_active {
                        return;
                    }

                    // Wake immediately if PostToolUse/Stop removes this mirror; otherwise fall back after 5s.
                    if tokio::time::timeout(post_wait, dismiss_rx).await.is_err() {
                        let timed_out_active = if let Ok(mut g) = mirrors.lock() {
                            if let Some(entry) = g.get_mut(&id_s) {
                                entry.submit_state = MirrorSubmitState::FallbackToApp;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if timed_out_active {
                            ui.send(UiEvent::AiApprovalMirrorStatus {
                                id: id_s,
                                status: MirrorCardStatus::AnswerInAntigravityApp,
                            });
                        }
                    }
                }
                Err(err) => {
                    eprintln!("[PipeServer] UIA mirror gagal untuk {}: {}", id_s, err);
                    let still_active = if let Ok(mut g) = mirrors.lock() {
                        if let Some(entry) = g.get_mut(&id_s) {
                            entry.submit_state = MirrorSubmitState::FallbackToApp;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if still_active {
                        ui.send(UiEvent::AiApprovalMirrorStatus {
                            id: id_s,
                            status: MirrorCardStatus::AnswerInAntigravityApp,
                        });
                    }
                }
            }
        });

        true
    }

    pub fn deny_all(&self) {
        {
            let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            for (_, entry) in guard.drain() {
                for (_, tx) in entry.waiters {
                    let _ = tx.send(PipeReply::simple("deny"));
                }
            }
        }
        {
            let mut mguard = self.mirrors.lock().unwrap_or_else(|e| e.into_inner());
            for (_, mut entry) in mguard.drain() {
                if let Some(tx) = entry.dismissed_tx.take() {
                    let _ = tx.send(());
                }
            }
        }
    }

    pub fn start(&self, rt: &tokio::runtime::Handle, ui: UiSender) {
        self.start_on_pipes(
            rt,
            ui,
            vec![PIPE_NAME.to_string(), LEGACY_PIPE_NAME.to_string()],
        );
    }

    pub fn start_on_pipes(
        &self,
        rt: &tokio::runtime::Handle,
        ui: UiSender,
        pipe_names: Vec<String>,
    ) {
        for pipe_name in pipe_names {
            let mgr = self.clone();
            let ui_pipe = ui.clone();
            rt.spawn(async move {
                loop {
                    let server = match ServerOptions::new()
                        .first_pipe_instance(false)
                        .reject_remote_clients(true)
                        .create(&pipe_name)
                    {
                        Ok(s) => s,
                        Err(e) => {
                            eprintln!(
                                "[PipeServer] Failed to create named pipe {}: {}. Retrying in 2s...",
                                pipe_name, e
                            );
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            continue;
                        }
                    };

                    if let Err(e) = server.connect().await {
                        eprintln!("[PipeServer] Connection error ({}): {}", pipe_name, e);
                        continue;
                    }

                    let ui_c = ui_pipe.clone();
                    let mgr_c = mgr.clone();

                    tokio::spawn(async move {
                        mgr_c.handle_connection(server, ui_c).await;
                    });
                }
            });
        }
    }

    async fn handle_connection(
        &self,
        server: tokio::net::windows::named_pipe::NamedPipeServer,
        ui_c: UiSender,
    ) {
        let (reader, mut writer) = tokio::io::split(server);
        let mut lines = BufReader::new(reader.take(MAX_PIPE_LINE_BYTES)).lines();

        let Ok(Some(line)) = lines.next_line().await else {
            return;
        };

        let mut req: ApprovalRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("[PipeServer] Invalid JSON request: {}", e);
                let _ = writer
                    .write_all(b"{\"decision\":\"deny\",\"error\":\"invalid json\"}\n")
                    .await;
                return;
            }
        };

        req.kind = req.kind.trim().chars().take(32).collect();
        req.conversation_id = req.conversation_id.trim().chars().take(128).collect();

        // Fire-and-forget lifecycle dismiss (`PostToolUse` / `Stop` / OpenCode replied/idle).
        if req.kind.eq_ignore_ascii_case("dismiss") {
            let dismiss_id: String = req.id.trim().chars().take(128).collect();
            self.dismiss_matching(&dismiss_id, &req.conversation_id, &ui_c);
            return;
        }

        if req.id.trim().is_empty() {
            req.id = format!("pipe-{}", NEXT_PIPE_ID.fetch_add(1, Ordering::Relaxed));
        } else {
            req.id = req.id.trim().chars().take(128).collect();
        }
        req.tool = req.tool.trim().chars().take(64).collect();
        req.source = req.source.trim().chars().take(64).collect();
        req.title = req.title.chars().take(600).collect();
        req.detail = req.detail.chars().take(2000).collect();
        req.cwd = req.cwd.chars().take(512).collect();
        req.last_user_input = req.last_user_input.chars().take(600).collect();
        req.transcript_path = req.transcript_path.chars().take(512).collect();
        if req.question_count == 0 && !req.options.is_empty() {
            req.question_count = 1;
        }
        req.options.truncate(8);
        for (idx, opt) in req.options.iter_mut().enumerate() {
            opt.label = opt.label.trim().chars().take(220).collect();
            opt.description = opt.description.trim().chars().take(260).collect();
            if opt.id.trim().is_empty() {
                opt.id = if opt.label.is_empty() {
                    format!("opt-{}", idx + 1)
                } else {
                    opt.label.clone()
                };
            } else {
                opt.id = opt.id.trim().chars().take(128).collect();
            }
        }
        req.options.retain(|o| !o.label.is_empty());

        let req_id = req.id.clone();

        // Prune very old mirror entries (> 3 min) defensively so map stays bounded.
        if let Ok(mut mg) = self.mirrors.lock() {
            mg.retain(|_, v| v.created_at.elapsed() < Duration::from_secs(180));
        }

        // If this exact id is ALREADY an active mirror card, immediately release duplicate hook with `allow`.
        if self.is_mirror_active(&req_id) {
            let resp_str = PipeReply::simple("allow").to_json_line();
            let _ = writer.write_all(resp_str.as_bytes()).await;
            let _ = writer.flush().await;
            return;
        }

        let is_question = req.kind.eq_ignore_ascii_case("question") && !req.options.is_empty();
        let surface = classify_agy_surface(&req.transcript_path);
        let eligible_agy_mirror = is_question
            && req.tool.eq_ignore_ascii_case("antigravity")
            && matches!(surface, AgySurface::DesktopApp | AgySurface::Ide)
            && !req.multi_select
            && req.question_count <= 1;

        if is_question {
            let fg_hwnd = if eligible_agy_mirror && self.enable_foreground_mirror {
                let last_in = req.last_user_input.clone();
                let q_txt = req.title.clone();
                tokio::task::spawn_blocking(move || {
                    check_agy_conversation_in_foreground(surface, &last_in, &q_txt)
                })
                .await
                .ok()
                .flatten()
            } else {
                None
            };

            let mode = decide_agy_question_mode(
                &req.tool,
                surface,
                req.multi_select,
                req.question_count.max(1),
                fg_hwnd.is_some(),
            );

            match mode {
                AgyQuestionMode::RedirectToAppOnly => {
                    if req.tool.eq_ignore_ascii_case("antigravity") {
                        req.mirror_mode = true;
                        req.mirror_status = if surface == AgySurface::Cli {
                            MirrorCardStatus::AnswerInAntigravityTerminal
                        } else {
                            MirrorCardStatus::AnswerInAntigravityApp
                        };
                        let inserted = {
                            let mut mg = self.mirrors.lock().unwrap_or_else(|e| e.into_inner());
                            let first = !mg.contains_key(&req_id);
                            mg.entry(req_id.clone()).or_insert(MirrorEntry {
                                conversation_id: req.conversation_id.clone(),
                                hwnd: fg_hwnd.unwrap_or(0),
                                surface,
                                req: req.clone(),
                                submit_state: MirrorSubmitState::FallbackToApp,
                                dismissed_tx: None,
                                created_at: Instant::now(),
                            });
                            first
                        };
                        if inserted {
                            ui_c.send(UiEvent::AiApprovalRequested(req));
                        }
                        let resp_str = PipeReply::simple("allow").to_json_line();
                        let _ = writer.write_all(resp_str.as_bytes()).await;
                        let _ = writer.flush().await;
                        return;
                    } else {
                        // Non-Antigravity multi-select / multi-question: fail open to native UI
                        // so a partial single-click answer is never submitted from the notch.
                        let resp_str = PipeReply::simple("dismiss").to_json_line();
                        let _ = writer.write_all(resp_str.as_bytes()).await;
                        let _ = writer.flush().await;
                        return;
                    }
                }
                AgyQuestionMode::MirrorInForeground => {
                    req.mirror_mode = true;
                    let inserted = {
                        let mut mg = self.mirrors.lock().unwrap_or_else(|e| e.into_inner());
                        let first = !mg.contains_key(&req_id);
                        mg.entry(req_id.clone()).or_insert(MirrorEntry {
                            conversation_id: req.conversation_id.clone(),
                            hwnd: fg_hwnd.unwrap_or(0),
                            surface,
                            req: req.clone(),
                            submit_state: MirrorSubmitState::Idle,
                            dismissed_tx: None,
                            created_at: Instant::now(),
                        });
                        first
                    };
                    if inserted {
                        ui_c.send(UiEvent::AiApprovalRequested(req));
                    }
                    let resp_str = PipeReply::simple("allow").to_json_line();
                    let _ = writer.write_all(resp_str.as_bytes()).await;
                    let _ = writer.flush().await;
                    return;
                }
                AgyQuestionMode::Blocking => {}
            }
        }

        // Blocking wait mode: deduplicate by `id` so multiple waiters share ONE card and ONE reply.
        let waiter_token = NEXT_WAITER_TOKEN.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = oneshot::channel::<PipeReply>();
        let is_first_waiter = {
            let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.get_mut(&req_id) {
                entry.waiters.push((waiter_token, tx));
                false
            } else {
                guard.insert(
                    req_id.clone(),
                    PendingEntry {
                        conversation_id: req.conversation_id.clone(),
                        req: req.clone(),
                        waiters: vec![(waiter_token, tx)],
                    },
                );
                true
            }
        };

        if is_first_waiter {
            ui_c.send(UiEvent::AiApprovalRequested(req.clone()));
        }

        let watch_fg = eligible_agy_mirror && self.enable_foreground_mirror && is_first_waiter;
        let deadline = tokio::time::Instant::now() + self.decision_timeout;
        let mut fg_tick = tokio::time::interval(Duration::from_millis(FOREGROUND_POLL_MS));
        fg_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let _ = fg_tick.tick().await;

        let reply = loop {
            tokio::select! {
                biased;
                res = &mut rx => match res {
                    Ok(rep) => break rep,
                    Err(_) => break PipeReply::simple("dismiss"),
                },
                _ = tokio::time::sleep_until(deadline) => {
                    eprintln!("[PipeServer] Approval request timed out for id: {}", req_id);
                    let drained = self.remove_waiter(&req_id, waiter_token);
                    if drained {
                        ui_c.send(UiEvent::AiApprovalDismissed { id: req_id.clone() });
                    }
                    break PipeReply::simple("dismiss");
                },
                _ = lines.next_line() => {
                    eprintln!("[PipeServer] Client closed pipe for id: {}", req_id);
                    let drained = self.remove_waiter(&req_id, waiter_token);
                    if drained {
                        ui_c.send(UiEvent::AiApprovalDismissed { id: req_id.clone() });
                    }
                    return;
                },
                _ = fg_tick.tick(), if watch_fg => {
                    let last_in = req.last_user_input.clone();
                    let q_txt = req.title.clone();
                    let found = tokio::task::spawn_blocking(move || {
                        check_agy_conversation_in_foreground(surface, &last_in, &q_txt)
                    })
                    .await
                    .ok()
                    .flatten();
                    if let Some(hwnd) = found {
                        self.promote_to_mirror(&req_id, hwnd, surface, &ui_c);
                    }
                }
            }
        };

        let resp_str = reply.to_json_line();
        let _ = writer.write_all(resp_str.as_bytes()).await;
        let _ = writer.flush().await;
    }

    /// Removes a single waiter token from `pending`. Returns `true` if that was the last waiter
    /// for `id` (and the entry was removed from `pending`).
    fn remove_waiter(&self, id: &str, waiter_token: u64) -> bool {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let should_remove = if let Some(entry) = guard.get_mut(id) {
            entry.waiters.retain(|(tok, _)| *tok != waiter_token);
            entry.waiters.is_empty()
        } else {
            false
        };
        if should_remove {
            guard.remove(id);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::agent_hooks::UNIVERSAL_AI_HOOK_CJS;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Child, Command, Output, Stdio};
    use std::sync::atomic::AtomicUsize;

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct ChildGuard(Option<Child>);

    impl ChildGuard {
        fn wait_output(mut self) -> Output {
            self.0
                .take()
                .expect("child already consumed")
                .wait_with_output()
                .expect("failed waiting for child")
        }

        fn kill_and_reap(mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    #[test]
    fn serializes_simple_and_option_pipe_replies() {
        let s: serde_json::Value =
            serde_json::from_str(&PipeReply::simple("allow").to_json_line()).unwrap();
        assert_eq!(s["decision"], "allow");

        let o: serde_json::Value =
            serde_json::from_str(&PipeReply::option("opt-2", "Pakai Tailscale").to_json_line())
                .unwrap();
        assert_eq!(o["decision"], "select");
        assert_eq!(o["selected"], "opt-2");
        assert_eq!(o["selectedLabel"], "Pakai Tailscale");
        assert_eq!(o["answer"], "Pakai Tailscale");
    }

    fn spawn_hook(
        hook_path: &std::path::Path,
        pipe_name: &str,
        agent: &str,
        payload_json: &str,
    ) -> ChildGuard {
        let mut child = Command::new("node")
            .arg(hook_path)
            .arg("--agent")
            .arg(agent)
            .env("DESKNOTCH_PIPE", pipe_name)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("node must be available to run ai-hook.cjs E2E test");
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload_json.as_bytes());
        }
        ChildGuard(Some(child))
    }

    fn wait_for_event<F>(
        rx: &crossbeam_channel::Receiver<UiEvent>,
        timeout: Duration,
        mut pred: F,
    ) -> Option<UiEvent>
    where
        F: FnMut(&UiEvent) -> bool,
    {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(rem.min(Duration::from_millis(50))) {
                Ok(ev) if pred(&ev) => return Some(ev),
                Ok(_) => continue,
                Err(_) => continue,
            }
        }
        None
    }

    #[test]
    fn mirror_submit_waits_for_post_tool_use_falls_back_after_timeout_and_never_sends_twice() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let (ui, rx) = UiSender::pair();
        let mgr = PipeServerManager::with_config(Duration::from_secs(10), false)
            .with_mirror_post_wait(Duration::from_millis(250));

        let insert_mirror = |id: &str| {
            let mut mg = mgr.mirrors.lock().unwrap();
            mg.insert(
                id.to_string(),
                MirrorEntry {
                    conversation_id: "conv-m".to_string(),
                    hwnd: 0,
                    surface: AgySurface::DesktopApp,
                    req: ApprovalRequest {
                        id: id.to_string(),
                        tool: "antigravity".to_string(),
                        kind: "question".to_string(),
                        title: "Pilih opsi?".to_string(),
                        mirror_mode: true,
                        question_count: 1,
                        ..Default::default()
                    },
                    submit_state: MirrorSubmitState::Idle,
                    dismissed_tx: None,
                    created_at: Instant::now(),
                },
            );
        };

        // Case A: UIA returns Ok(()) -> card MUST stay in SendingToAntigravity (NOT dismissed!)
        // until PostToolUse arrives; calling again MUST NOT invoke runner a second time.
        insert_mirror("m-post-ok");
        let calls_a = Arc::new(AtomicUsize::new(0));
        let ca1 = Arc::clone(&calls_a);
        assert!(mgr.answer_mirror_option_with_runner(
            rt.handle(),
            ui.clone(),
            "m-post-ok",
            move |_, _, _| {
                ca1.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        ));
        // Second click while sending/waiting MUST NOT run again
        let ca2 = Arc::clone(&calls_a);
        assert!(mgr.answer_mirror_option_with_runner(
            rt.handle(),
            ui.clone(),
            "m-post-ok",
            move |_, _, _| {
                ca2.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        ));
        assert!(wait_for_event(&rx, Duration::from_secs(1), |e| {
            matches!(
                e,
                UiEvent::AiApprovalMirrorStatus {
                    id,
                    status: MirrorCardStatus::SendingToAntigravity
                } if id == "m-post-ok"
            )
        })
        .is_some());
        std::thread::sleep(Duration::from_millis(60));
        assert!(
            mgr.is_mirror_active("m-post-ok"),
            "card must remain active until PostToolUse arrives"
        );
        // PostToolUse arrives before timeout -> closes card cleanly without AnswerInAntigravityApp
        mgr.dismiss_matching("m-post-ok", "conv-m", &ui);
        assert!(wait_for_event(&rx, Duration::from_secs(1), |e| {
            matches!(e, UiEvent::AiApprovalDismissed { id } if id == "m-post-ok")
        })
        .is_some());
        assert!(wait_for_event(&rx, Duration::from_millis(320), |e| {
            matches!(
                e,
                UiEvent::AiApprovalMirrorStatus {
                    id,
                    status: MirrorCardStatus::AnswerInAntigravityApp
                } if id == "m-post-ok"
            )
        })
        .is_none());
        assert_eq!(calls_a.load(Ordering::SeqCst), 1);

        // Case B: UIA returns Ok(()) but PostToolUse NEVER arrives -> falls back to AnswerInAntigravityApp
        // after mirror_post_wait (5s in prod, 250ms here) and STILL refuses double-submit.
        insert_mirror("m-post-timeout");
        let calls_b = Arc::new(AtomicUsize::new(0));
        let cb1 = Arc::clone(&calls_b);
        assert!(mgr.answer_mirror_option_with_runner(
            rt.handle(),
            ui.clone(),
            "m-post-timeout",
            move |_, _, _| {
                cb1.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        ));
        assert!(wait_for_event(&rx, Duration::from_secs(2), |e| {
            matches!(
                e,
                UiEvent::AiApprovalMirrorStatus {
                    id,
                    status: MirrorCardStatus::AnswerInAntigravityApp
                } if id == "m-post-timeout"
            )
        })
        .is_some());
        // Still refuses a second send after fallback
        let cb2 = Arc::clone(&calls_b);
        assert!(mgr.answer_mirror_option_with_runner(
            rt.handle(),
            ui.clone(),
            "m-post-timeout",
            move |_, _, _| {
                cb2.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        ));
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(calls_b.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn e2e_real_node_hook_covers_answer_post_stop_kill_dup_timeout_and_late_reply() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let tmp_guard = TempDirGuard(std::env::temp_dir().join(format!(
            "selabar-e2e-hook-{}-{}",
            std::process::id(),
            NEXT_PIPE_ID.fetch_add(1, Ordering::Relaxed)
        )));
        std::fs::create_dir_all(&tmp_guard.0).unwrap();
        let hook_path = tmp_guard.0.join("ai-hook.cjs");
        std::fs::write(&hook_path, UNIVERSAL_AI_HOOK_CJS).unwrap();

        let pipe_name = format!(
            r"\\.\pipe\selabar-ai-e2e-{}-{}",
            std::process::id(),
            NEXT_PIPE_ID.fetch_add(1, Ordering::Relaxed)
        );
        let (ui, rx) = UiSender::pair();
        let mgr = PipeServerManager::with_config(Duration::from_secs(2), false);
        mgr.start_on_pipes(rt.handle(), ui.clone(), vec![pipe_name.clone()]);
        std::thread::sleep(Duration::from_millis(120));

        let pre_payload = |id: &str, conv: &str| {
            serde_json::json!({
                "hookEventName": "PreToolUse",
                "conversationId": conv,
                "lastUserInput": "e2e-test-conversation-unique-prompt",
                "transcriptPath": "C:\\temp\\.gemini\\antigravity\\brain\\conv\\transcript.jsonl",
                "cwd": "C:\\temp",
                "toolCall": {
                    "id": id,
                    "name": "ask_question",
                    "args": {
                        "questions": [{
                            "question": "Pilih database untuk proyek ini?",
                            "options": ["SQLite lokal", "Postgres"]
                        }]
                    }
                }
            })
            .to_string()
        };

        // 1) Dijawab di notch -> hook menerima deny + reason dengan opsi terpilih
        let c1 = spawn_hook(&hook_path, &pipe_name, "agy", &pre_payload("q-notch-1", "conv-1"));
        let ev1 = wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "q-notch-1")
        })
        .expect("must receive AiApprovalRequested for q-notch-1");
        if let UiEvent::AiApprovalRequested(r) = ev1 {
            assert_eq!(r.conversation_id, "conv-1");
            assert_eq!(r.question_count, 1);
            assert!(!r.mirror_mode);
        }
        assert!(mgr.has_pending("q-notch-1"));
        assert!(mgr.respond_option("q-notch-1", "1", "SQLite lokal"));
        let out1 = c1.wait_output();
        assert!(out1.status.success());
        let json1: serde_json::Value =
            serde_json::from_str(String::from_utf8_lossy(&out1.stdout).trim()).unwrap();
        assert_eq!(json1["decision"], "deny");
        assert!(json1["reason"].as_str().unwrap().contains("SQLite lokal"));
        assert!(!mgr.respond_option("q-notch-1", "2", "Postgres"));

        // 2) Dijawab di aplikasi (PostToolUse dengan toolCall.id yang sama) -> kartu ditutup
        let c2 = spawn_hook(&hook_path, &pipe_name, "agy", &pre_payload("q-post-2", "conv-2"));
        assert!(wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "q-post-2")
        })
        .is_some());
        let post_payload = serde_json::json!({
            "hookEventName": "PostToolUse",
            "conversationId": "conv-2",
            "toolCall": { "id": "q-post-2", "name": "ask_question", "args": {} }
        })
        .to_string();
        let c2_post = spawn_hook(&hook_path, &pipe_name, "agy", &post_payload);
        let post_out = c2_post.wait_output();
        assert!(post_out.status.success());
        assert_eq!(String::from_utf8_lossy(&post_out.stdout).trim(), "{}");
        assert!(wait_for_event(&rx, Duration::from_secs(3), |e| {
            matches!(e, UiEvent::AiApprovalDismissed { id } if id == "q-post-2")
        })
        .is_some());
        let pre_out2 = c2.wait_output();
        assert!(pre_out2.status.success());
        assert!(
            String::from_utf8_lossy(&pre_out2.stdout).trim().is_empty(),
            "dismissed pre hook must fail open (empty stdout), never fake deny"
        );
        assert!(!mgr.has_pending("q-post-2"));
        assert!(!mgr.respond_option("q-post-2", "1", "SQLite lokal"));

        // 3) Agent di-Stop (Stop hook dengan conversationId yang sama) -> kartu ditutup
        let c3 = spawn_hook(&hook_path, &pipe_name, "agy", &pre_payload("q-stop-3", "conv-stop-3"));
        assert!(wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "q-stop-3")
        })
        .is_some());
        let stop_payload = serde_json::json!({
            "hookEventName": "Stop",
            "conversationId": "conv-stop-3",
            "terminationReason": "USER_CANCELED"
        })
        .to_string();
        let c3_stop = spawn_hook(&hook_path, &pipe_name, "agy", &stop_payload);
        let stop_out = c3_stop.wait_output();
        assert!(stop_out.status.success());
        assert_eq!(String::from_utf8_lossy(&stop_out.stdout).trim(), "{}");
        assert!(wait_for_event(&rx, Duration::from_secs(3), |e| {
            matches!(e, UiEvent::AiApprovalDismissed { id } if id == "q-stop-3")
        })
        .is_some());
        let _ = c3.wait_output();
        assert!(!mgr.has_pending("q-stop-3"));

        // 4) Proses hook dimatikan paksa -> pipe putus -> kartu ditutup & has_pending false
        let c4 = spawn_hook(&hook_path, &pipe_name, "agy", &pre_payload("q-kill-4", "conv-4"));
        assert!(wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "q-kill-4")
        })
        .is_some());
        c4.kill_and_reap();
        assert!(wait_for_event(&rx, Duration::from_secs(3), |e| {
            matches!(e, UiEvent::AiApprovalDismissed { id } if id == "q-kill-4")
        })
        .is_some());
        assert!(!mgr.has_pending("q-kill-4"));

        // 5) Id ganda datang dua kali -> 1 kartu saja, 1 jawaban, KEDUA penunggu dapat jawaban sama
        let c5a = spawn_hook(&hook_path, &pipe_name, "agy", &pre_payload("q-dup-5", "conv-5"));
        assert!(wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "q-dup-5")
        })
        .is_some());
        let c5b = spawn_hook(&hook_path, &pipe_name, "agy", &pre_payload("q-dup-5", "conv-5"));
        let dup_card = wait_for_event(&rx, Duration::from_millis(450), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "q-dup-5")
        });
        assert!(dup_card.is_none(), "duplicate id must NOT create a second card");
        assert!(mgr.respond_option("q-dup-5", "2", "Postgres"));
        let out5a = c5a.wait_output();
        let out5b = c5b.wait_output();
        assert_eq!(out5a.stdout, out5b.stdout, "both waiters must receive identical reply");
        let j5a: serde_json::Value =
            serde_json::from_str(String::from_utf8_lossy(&out5a.stdout).trim()).unwrap();
        assert_eq!(j5a["decision"], "deny");
        assert!(j5a["reason"].as_str().unwrap().contains("Postgres"));

        // 6) Waktu habis (timeout 2s di server tes) -> kartu ditutup, hook keluar bersih tanpa deny palsu
        let c6 = spawn_hook(&hook_path, &pipe_name, "agy", &pre_payload("q-timeout-6", "conv-6"));
        assert!(wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "q-timeout-6")
        })
        .is_some());
        assert!(wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalDismissed { id } if id == "q-timeout-6")
        })
        .is_some());
        let out6 = c6.wait_output();
        assert!(out6.status.success());
        assert!(
            String::from_utf8_lossy(&out6.stdout).trim().is_empty(),
            "timeout must fail open (empty stdout), never fake deny"
        );
        assert!(!mgr.has_pending("q-timeout-6"));

        // 7) Pilihan ganda (is_multi_select) -> hook langsung mendapat `allow`, kartu memakai status enum
        let multi_payload = serde_json::json!({
            "hookEventName": "PreToolUse",
            "conversationId": "conv-multi-7",
            "lastUserInput": "e2e-test-multi-select-prompt",
            "transcriptPath": "C:\\temp\\.gemini\\antigravity\\brain\\conv\\transcript.jsonl",
            "cwd": "C:\\temp",
            "toolCall": {
                "id": "q-multi-7",
                "name": "ask_question",
                "args": {
                    "questions": [{
                        "question": "Pilih semua fitur yang diinginkan",
                        "is_multi_select": true,
                        "options": ["Fitur A", "Fitur B"]
                    }]
                }
            }
        })
        .to_string();
        let c7 = spawn_hook(&hook_path, &pipe_name, "agy", &multi_payload);
        let out7 = c7.wait_output();
        assert!(out7.status.success());
        let j7: serde_json::Value =
            serde_json::from_str(String::from_utf8_lossy(&out7.stdout).trim()).unwrap();
        assert_eq!(j7["decision"], "allow");
        let ev7 = wait_for_event(&rx, Duration::from_secs(3), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "q-multi-7")
        })
        .expect("must emit redirect notice card for multi-select");
        if let UiEvent::AiApprovalRequested(r) = ev7 {
            assert!(r.mirror_mode);
            assert!(r.multi_select);
            assert_eq!(r.mirror_status, MirrorCardStatus::AnswerInAntigravityApp);
        }
        assert!(!mgr.has_pending("q-multi-7"));
        assert!(mgr.is_mirror_active("q-multi-7"));

        let post7 = serde_json::json!({
            "hookEventName": "PostToolUse",
            "conversationId": "conv-multi-7",
            "toolCall": { "id": "q-multi-7", "name": "ask_question", "args": {} }
        })
        .to_string();
        let c7_post = spawn_hook(&hook_path, &pipe_name, "agy", &post7);
        let _ = c7_post.wait_output();
        assert!(wait_for_event(&rx, Duration::from_secs(3), |e| {
            matches!(e, UiEvent::AiApprovalDismissed { id } if id == "q-multi-7")
        })
        .is_some());
        assert!(!mgr.is_mirror_active("q-multi-7"));
        assert!(!mgr.answer_mirror_option(rt.handle(), ui.clone(), "q-multi-7", "1", "Fitur A", 1));

        // 8) Claude Code: PreToolUse + PostToolUse & Stop
        let cl_pre = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "session_id": "cl-sess-8",
            "tool_use_id": "toolu_cl_8",
            "tool_name": "AskUserQuestion",
            "tool_input": {
                "questions": [{
                    "question": "Pilih runner tes?",
                    "header": "Runner",
                    "options": [
                        { "label": "cargo test", "description": "Standar" },
                        { "label": "nextest", "description": "Paralel" }
                    ]
                }]
            }
        })
        .to_string();
        let c8 = spawn_hook(&hook_path, &pipe_name, "claude", &cl_pre);
        assert!(wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "toolu_cl_8" && r.conversation_id == "cl-sess-8")
        })
        .is_some());
        let cl_post = serde_json::json!({
            "hook_event_name": "PostToolUse",
            "session_id": "cl-sess-8",
            "tool_use_id": "toolu_cl_8",
            "tool_name": "AskUserQuestion"
        })
        .to_string();
        let c8_post = spawn_hook(&hook_path, &pipe_name, "claude", &cl_post);
        let out8_post = c8_post.wait_output();
        assert!(out8_post.status.success());
        assert!(String::from_utf8_lossy(&out8_post.stdout).trim().is_empty());
        assert!(wait_for_event(&rx, Duration::from_secs(3), |e| {
            matches!(e, UiEvent::AiApprovalDismissed { id } if id == "toolu_cl_8")
        })
        .is_some());
        let _ = c8.wait_output();
        assert!(!mgr.has_pending("toolu_cl_8"));

        let cl_pre2 = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "session_id": "cl-sess-stop",
            "tool_use_id": "toolu_cl_stop",
            "tool_name": "AskUserQuestion",
            "tool_input": {
                "questions": [{
                    "question": "Lanjut deploy?",
                    "options": ["Ya", "Nanti"]
                }]
            }
        })
        .to_string();
        let c8b = spawn_hook(&hook_path, &pipe_name, "claude", &cl_pre2);
        assert!(wait_for_event(&rx, Duration::from_secs(4), |e| {
            matches!(e, UiEvent::AiApprovalRequested(r) if r.id == "toolu_cl_stop")
        })
        .is_some());
        let cl_stop = serde_json::json!({
            "hook_event_name": "Stop",
            "session_id": "cl-sess-stop"
        })
        .to_string();
        let c8b_stop = spawn_hook(&hook_path, &pipe_name, "claude", &cl_stop);
        let out8b_stop = c8b_stop.wait_output();
        assert!(out8b_stop.status.success());
        assert!(String::from_utf8_lossy(&out8b_stop.stdout).trim().is_empty());
        assert!(wait_for_event(&rx, Duration::from_secs(3), |e| {
            matches!(e, UiEvent::AiApprovalDismissed { id } if id == "toolu_cl_stop")
        })
        .is_some());
        let _ = c8b.wait_output();
        assert!(!mgr.has_pending("toolu_cl_stop"));
    }
}

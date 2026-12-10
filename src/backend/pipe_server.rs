use crate::events::{ApprovalRequest, UiEvent, UiSender};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::sync::oneshot;

const MAX_PIPE_LINE_BYTES: u64 = 64 * 1024;
static NEXT_PIPE_ID: AtomicU64 = AtomicU64::new(1);

pub const PIPE_NAME: &str = r"\\.\pipe\selabar-ai";
pub const LEGACY_PIPE_NAME: &str = r"\\.\pipe\desknotch-ai";

#[derive(Debug, Clone)]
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

#[derive(Clone)]
pub struct PipeServerManager {
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<PipeReply>>>>,
}

impl PipeServerManager {
    pub fn new() -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn respond(&self, id: &str, decision: &str) -> bool {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = guard.remove(id) {
            let _ = tx.send(PipeReply::simple(decision));
            true
        } else {
            false
        }
    }

    pub fn respond_option(&self, id: &str, selected_id: &str, selected_label: &str) -> bool {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = guard.remove(id) {
            let _ = tx.send(PipeReply::option(selected_id, selected_label));
            true
        } else {
            false
        }
    }

    pub fn has_pending(&self, id: &str) -> bool {
        self.pending
            .lock()
            .map(|g| g.contains_key(id))
            .unwrap_or(false)
    }

    pub fn deny_all(&self) {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        for (_, tx) in guard.drain() {
            let _ = tx.send(PipeReply::simple("deny"));
        }
    }

    pub fn start(&self, rt: &tokio::runtime::Handle, ui: UiSender) {
        for pipe_name in [PIPE_NAME, LEGACY_PIPE_NAME] {
            let pending_map = Arc::clone(&self.pending);
            let ui_pipe = ui.clone();
            rt.spawn(async move {
                loop {
                    let server = match ServerOptions::new()
                        .first_pipe_instance(false)
                        .reject_remote_clients(true)
                        .create(pipe_name)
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
                    let pending = Arc::clone(&pending_map);

                    tokio::spawn(async move {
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

                        if req.id.trim().is_empty() {
                            req.id = format!(
                                "pipe-{}",
                                NEXT_PIPE_ID.fetch_add(1, Ordering::Relaxed)
                            );
                        } else {
                            req.id = req.id.chars().take(128).collect();
                        }
                        req.tool = req.tool.chars().take(64).collect();
                        req.source = req.source.chars().take(64).collect();
                        req.kind = req.kind.chars().take(32).collect();
                        req.title = req.title.chars().take(240).collect();
                        req.detail = req.detail.chars().take(2000).collect();
                        req.cwd = req.cwd.chars().take(512).collect();
                        req.options.truncate(8);
                        for (idx, opt) in req.options.iter_mut().enumerate() {
                            opt.label = opt.label.trim().chars().take(140).collect();
                            opt.description = opt.description.trim().chars().take(220).collect();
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
                        let (tx, rx) = oneshot::channel::<PipeReply>();

                        {
                            let mut guard = pending.lock().unwrap_or_else(|e| e.into_inner());
                            guard.insert(req_id.clone(), tx);
                        }

                        ui_c.send(UiEvent::AiApprovalRequested(req));

                        let reply = tokio::select! {
                            biased;
                            res = tokio::time::timeout(Duration::from_secs(112), rx) => match res {
                                Ok(Ok(rep)) => rep,
                                Ok(Err(_)) => PipeReply::simple("deny"),
                                Err(_) => {
                                    eprintln!("[PipeServer] Approval request timed out for id: {}", req_id);
                                    {
                                        let mut guard = pending.lock().unwrap_or_else(|e| e.into_inner());
                                        guard.remove(&req_id);
                                    }
                                    ui_c.send(UiEvent::AiApprovalDismissed { id: req_id });
                                    PipeReply::simple("dismiss")
                                }
                            },
                            _ = lines.next_line() => {
                                eprintln!("[PipeServer] Client closed pipe for id: {}", req_id);
                                {
                                    let mut guard = pending.lock().unwrap_or_else(|e| e.into_inner());
                                    guard.remove(&req_id);
                                }
                                ui_c.send(UiEvent::AiApprovalDismissed { id: req_id });
                                return;
                            }
                        };

                        let resp_str = reply.to_json_line();
                        let _ = writer.write_all(resp_str.as_bytes()).await;
                        let _ = writer.flush().await;
                    });
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

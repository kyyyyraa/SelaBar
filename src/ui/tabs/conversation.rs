use crate::backend::clipboard::PastedAttachment;
use crate::backend::integrations;
use crate::backend::BackendServices;
use crate::events::{
    OpenBotAgentInfo, OpenBotChannelInfo, OpenBotChatMessage, PttMode, UiEvent,
};
use crate::logic::executor;
use crate::logic::harness::{self, ParsedInput};
use crate::logic::router::{
    active_session_id as resolve_store_active_id, convo_remember_in_session, session_create,
    session_delete, session_switch, RouterSurface,
};
use crate::state::{ChatSession, ConvoEntry, Settings};
use crate::ui::companion::{CompanionMood, CompanionRenderer, CompanionState};
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::widgets::{
    append_unique_attachments, draw_attachment_chips, draw_pill_btn, CursorKind, HitRegistry,
    ScrollState, TextInputState, TextInputStyle, UiInput,
};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ChatTargetMode {
    #[default]
    LocalAi,
    OpenBotAgent {
        id: String,
        name: String,
        thread_id: String,
    },
    OpenBotChannel {
        id: String,
        name: String,
    },
}

impl ChatTargetMode {
    pub fn key(&self) -> String {
        match self {
            ChatTargetMode::LocalAi => "local".to_string(),
            ChatTargetMode::OpenBotAgent { id, .. } => format!("agent:{}", id),
            ChatTargetMode::OpenBotChannel { id, .. } => format!("channel:{}", id),
        }
    }

    pub fn is_openbot(&self) -> bool {
        !matches!(self, ChatTargetMode::LocalAi)
    }
}

#[derive(Default)]
pub struct ConvoTabState {
    pub input: TextInputState,
    pub attachments: Vec<PastedAttachment>,
    pub scroll: ScrollState,
    pub last_len: usize,
    pub last_thinking: bool,
    pub last_live_cmd: String,
    pub scroll_pending_bottom: bool,
    pub sessions_open: bool,
    pub sessions_anim: f32,
    pub sessions_vel: f32,
    pub sessions_scroll: ScrollState,
    pub next_run_id: u64,
    pub target_mode: ChatTargetMode,
    pub ob_agents: Vec<OpenBotAgentInfo>,
    pub ob_channels: Vec<OpenBotChannelInfo>,
    pub ob_messages: HashMap<String, Vec<OpenBotChatMessage>>,
    pub ob_workspace_requested: bool,
    pub ob_auto_switched: bool,
    pub ob_thinking_key: Option<String>,
    pub ob_error: String,
    pub last_ob_poll_ms: u64,
}

impl ConvoTabState {
    pub fn is_animating(&self) -> bool {
        let tgt = if self.sessions_open { 1.0 } else { 0.0 };
        (tgt - self.sessions_anim).abs() > 0.005 || self.sessions_vel.abs() > 0.04
    }

    pub fn apply_openbot_workspace(
        &mut self,
        agents: Vec<OpenBotAgentInfo>,
        channels: Vec<OpenBotChannelInfo>,
        openbot_enabled: bool,
        preferred_agent_id: &str,
        svc: &BackendServices,
    ) {
        self.ob_agents = agents;
        self.ob_channels = channels;
        if openbot_enabled && !self.ob_auto_switched {
            self.ob_auto_switched = true;
            if let Some(ag) = self
                .ob_agents
                .iter()
                .find(|a| !preferred_agent_id.is_empty() && a.id == preferred_agent_id)
                .or_else(|| self.ob_agents.first())
            {
                let next = ChatTargetMode::OpenBotAgent {
                    id: ag.id.clone(),
                    name: ag.name.clone(),
                    thread_id: ag.thread_id.clone(),
                };
                self.select_openbot_target(next, svc);
            } else if let Some(ch) = self.ob_channels.first() {
                let next = ChatTargetMode::OpenBotChannel {
                    id: ch.id.clone(),
                    name: ch.name.clone(),
                };
                self.select_openbot_target(next, svc);
            }
        }
    }

    pub fn select_openbot_target(&mut self, mode: ChatTargetMode, svc: &BackendServices) {
        self.target_mode = mode.clone();
        self.ob_error.clear();
        self.scroll_pending_bottom = true;
        let key = mode.key();
        let ui = svc.ui.clone();
        match mode {
            ChatTargetMode::LocalAi => {}
            ChatTargetMode::OpenBotAgent {
                name, thread_id, ..
            } => {
                svc.rt.spawn_blocking(move || {
                    let msgs = integrations::read_openbot_agent_messages(&thread_id, &name, 40);
                    ui.send(UiEvent::OpenBotHistoryLoaded {
                        target_key: key,
                        messages: msgs,
                    });
                });
            }
            ChatTargetMode::OpenBotChannel { id, .. } => {
                svc.rt.spawn_blocking(move || {
                    let msgs = integrations::read_openbot_channel_messages(&id, 50);
                    ui.send(UiEvent::OpenBotHistoryLoaded {
                        target_key: key,
                        messages: msgs,
                    });
                });
            }
        }
    }
}

/// Draws an OpenBot Bloub-style mascot avatar (pill/rounded body + highlight + vertical eyes).
pub fn draw_openbot_avatar(d2d: &mut D2dEngine, rect: Rect, color_hex: &str, seed: &str) {
    let base = Color::from_hex(color_hex);
    let is_pill = integrations::openbot_avatar_shape_is_pill(seed);
    let body = if is_pill {
        let bh = (rect.h * 0.72).max(8.0);
        let bw = rect.w.max(bh * 1.18);
        Rect::new(rect.center_x() - bw * 0.5, rect.center_y() - bh * 0.5, bw, bh)
    } else {
        let side = rect.w.min(rect.h).max(8.0);
        Rect::new(rect.center_x() - side * 0.5, rect.center_y() - side * 0.5, side, side)
    };
    let rad = if is_pill {
        body.h * 0.48
    } else {
        body.h * 0.36
    };
    d2d.fill_rounded_rect(body, rad, base);
    // Subtle glossy top highlight like OpenBot's plush Bloub
    let hi = Rect::new(
        body.x + body.w * 0.18,
        body.y + body.h * 0.12,
        body.w * 0.64,
        (body.h * 0.24).max(2.0),
    );
    d2d.fill_rounded_rect(hi, hi.h * 0.5, Color::white(0.22));
    // Two cute vertical white eyes
    let eye_w = (body.w * 0.13).clamp(1.6, 3.4);
    let eye_h = (body.h * 0.30).clamp(2.8, 6.2);
    let eye_gap = (body.w * 0.12).clamp(1.6, 3.6);
    let ey = body.center_y() - eye_h * 0.46;
    let ex1 = body.center_x() - eye_gap * 0.5 - eye_w;
    let ex2 = body.center_x() + eye_gap * 0.5;
    d2d.fill_rounded_rect(Rect::new(ex1, ey, eye_w, eye_h), eye_w * 0.5, Color::white(0.95));
    d2d.fill_rounded_rect(Rect::new(ex2, ey, eye_w, eye_h), eye_w * 0.5, Color::white(0.95));
}

/// Draws a dual overlapping mini-Bloub avatar badge for OpenBot multi-bot channels.
pub fn draw_openbot_channel_avatar(
    d2d: &mut D2dEngine,
    rect: Rect,
    members: &[(&str, &str)],
) {
    let (c1, s1) = members.first().copied().unwrap_or(("#e8483f", "first-bot:face:67"));
    let (c2, s2) = members.get(1).copied().unwrap_or(("#8b5cf6", "first-bot:face:21"));
    let r1 = Rect::new(rect.x, rect.center_y() - rect.h * 0.38, rect.w * 0.66, rect.h * 0.68);
    let r2 = Rect::new(
        rect.right() - rect.w * 0.66,
        rect.center_y() - rect.h * 0.28,
        rect.w * 0.66,
        rect.h * 0.68,
    );
    draw_openbot_avatar(d2d, r1, c1, s1);
    draw_openbot_avatar(d2d, r2, c2, s2);
}

fn sender_badge_color(name: &str) -> Color {
    let mut h: u32 = 2166136261;
    for b in name.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    const PALETTE: [(u8, u8, u8); 6] = [
        (167, 139, 250), // violet
        (56, 189, 248),  // sky
        (52, 211, 153),  // emerald
        (251, 146, 60),  // orange
        (244, 114, 182), // pink
        (250, 204, 21),  // amber
    ];
    let (r, g, b) = PALETTE[(h as usize) % PALETTE.len()];
    Color::rgb(r, g, b)
}

#[allow(clippy::too_many_arguments)]
pub fn draw_conversation(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    settings: &Settings,
    custom_photo: &str,
    entries: &[ConvoEntry],
    sessions: &[ChatSession],
    active_session_id: &str,
    thinking: bool,
    live_cmd: &str,
    live_running: bool,
    live_ok: Option<bool>,
    voice_live: bool,
    voice_rms: [f32; 5],
    state: &mut ConvoTabState,
    comp_renderer: &mut CompanionRenderer,
    comp_state: &mut CompanionState,
    svc: &BackendServices,
    input: &UiInput,
) {
    state.input.multiline = true;
    state.input.rich_paste = true;

    // Auto-discover OpenBot bots & channels on first visit when OpenBot is enabled or DB exists
    if !state.ob_workspace_requested {
        state.ob_workspace_requested = true;
        let ui = svc.ui.clone();
        svc.rt.spawn_blocking(move || {
            let ws = integrations::read_openbot_workspace();
            ui.send(UiEvent::OpenBotWorkspaceLoaded {
                agents: ws.agents,
                channels: ws.channels,
            });
        });
    }
    if !settings.openbot_enabled && state.target_mode.is_openbot() {
        state.target_mode = ChatTargetMode::LocalAi;
    }

    let is_ob_mode = settings.openbot_enabled && state.target_mode.is_openbot();
    let is_ob_channel =
        is_ob_mode && matches!(state.target_mode, ChatTargetMode::OpenBotChannel { .. });
    if is_ob_mode && input.now_ms.saturating_sub(state.last_ob_poll_ms) >= 3500 {
        state.last_ob_poll_ms = input.now_ms;
        let mode_c = state.target_mode.clone();
        let key_c = mode_c.key();
        let ui = svc.ui.clone();
        svc.rt.spawn_blocking(move || match mode_c {
            ChatTargetMode::OpenBotAgent {
                name, thread_id, ..
            } => {
                let msgs = integrations::read_openbot_agent_messages(&thread_id, &name, 40);
                ui.send(UiEvent::OpenBotHistoryLoaded {
                    target_key: key_c,
                    messages: msgs,
                });
            }
            ChatTargetMode::OpenBotChannel { id, .. } => {
                let msgs = integrations::read_openbot_channel_messages(&id, 50);
                ui.send(UiEvent::OpenBotHistoryLoaded {
                    target_key: key_c,
                    messages: msgs,
                });
            }
            ChatTargetMode::LocalAi => {}
        });
    }
    let ob_key = state.target_mode.key();
    let ob_thinking = is_ob_mode && state.ob_thinking_key.as_deref() == Some(ob_key.as_str());
    let effective_thinking = if is_ob_mode { ob_thinking } else { thinking };

    let inp_txt_st = TextStyle::default()
        .size(11.5)
        .color(Color::white(0.92))
        .line_height(16.0);
    let full_bar_w = (notch_rect.w - 32.0).max(120.0);
    let inp_avail_w = (full_bar_w - 34.0).max(60.0);
    let inp_h = state.input.measure_composer_height(
        d2d,
        inp_avail_w,
        14.0,
        62.0,
        &inp_txt_st,
        30.0,
        76.0,
    );
    let att_h = if !state.attachments.is_empty() && !is_ob_mode {
        34.0
    } else {
        0.0
    };

    let bar = Rect::new(
        notch_rect.x + 16.0,
        notch_rect.bottom() - 12.0 - inp_h,
        full_bar_w,
        inp_h,
    );

    // Top Selector Bar: supports OpenBot channels + bots + SelaBar AI sessions
    let active_sess = sessions
        .iter()
        .find(|s| s.id == active_session_id)
        .or_else(|| sessions.first());
    let active_title = active_sess
        .map(|s| s.title.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Main");
    let hdr_y = notch_rect.y + 40.0;

    let (sess_lbl, header_accent, hdr_agent_av) = match &state.target_mode {
        ChatTargetMode::OpenBotChannel { name, .. } if settings.openbot_enabled => (
            format!("# {}  ▾", name),
            Some(Color::rgb(167, 139, 250)),
            None,
        ),
        ChatTargetMode::OpenBotAgent { id, name, .. } if settings.openbot_enabled => {
            let av = state
                .ob_agents
                .iter()
                .find(|a| a.id == *id)
                .map(|a| (a.avatar_color.clone(), a.avatar_seed.clone()))
                .unwrap_or_else(|| ("#8b5cf6".to_string(), id.clone()));
            (format!("{}  ▾", name), Some(Color::rgb(139, 92, 246)), Some(av))
        }
        _ => (format!("{}  ▾", active_title), None, None),
    };

    let sess_st = TextStyle::default().size(10.5).semibold().nowrap();
    let (sw, _) = d2d.measure_text(&sess_lbl, 210.0, &sess_st);
    let av_pad = if hdr_agent_av.is_some() || is_ob_channel {
        18.0
    } else {
        0.0
    };
    let sess_w = (sw + 22.0 + av_pad).clamp(96.0, 248.0);
    let sess_btn_r = Rect::new(notch_rect.x + 16.0, hdr_y, sess_w, 22.0);
    let sbh = hits.register(
        "convo_sess_btn",
        sess_btn_r,
        CursorKind::Pointer,
        Some(if settings.openbot_enabled {
            "Switch OpenBot channel, bot, or SelaBar AI".to_string()
        } else {
            "Select or switch chat session".to_string()
        }),
        input,
    );
    let btn_bg = if let Some(ac) = header_accent {
        ac.with_alpha(if state.sessions_open || sbh.hovered { 0.24 } else { 0.14 })
    } else {
        Color::white(if state.sessions_open || sbh.hovered { 0.14 } else { 0.08 })
    };
    let btn_border = if let Some(ac) = header_accent {
        ac.with_alpha(if state.sessions_open { 0.55 } else { 0.34 })
    } else {
        Color::white(if state.sessions_open { 0.28 } else { 0.12 })
    };
    d2d.fill_rounded_rect(sess_btn_r, 11.0, btn_bg);
    d2d.stroke_rounded_rect(sess_btn_r, 11.0, 1.0, btn_border);
    if is_ob_channel {
        let pairs: Vec<(String, String)> = state
            .ob_agents
            .iter()
            .take(2)
            .map(|a| (a.avatar_color.clone(), a.avatar_seed.clone()))
            .collect();
        let pref: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(c, s)| (c.as_str(), s.as_str()))
            .collect();
        draw_openbot_channel_avatar(
            d2d,
            Rect::new(sess_btn_r.x + 7.0, sess_btn_r.center_y() - 7.0, 16.0, 14.0),
            &pref,
        );
    } else if let Some((ref c, ref s)) = hdr_agent_av {
        draw_openbot_avatar(
            d2d,
            Rect::new(sess_btn_r.x + 7.0, sess_btn_r.center_y() - 6.0, 15.0, 12.0),
            c,
            s,
        );
    }
    d2d.draw_text(
        &sess_lbl,
        Rect::new(
            sess_btn_r.x + 10.0 + av_pad,
            sess_btn_r.y,
            (sess_btn_r.w - 16.0 - av_pad).max(40.0),
            sess_btn_r.h,
        ),
        &sess_st.clone().color(Color::white(0.94)).vcenter().ellipsis(),
    );
    if sbh.clicked {
        state.sessions_open = !state.sessions_open;
    }

    let mut next_x = sess_btn_r.right() + 6.0;
    if is_ob_mode {
        // Channel member badge or OpenBot badge + Refresh button
        let badge_txt = match &state.target_mode {
            ChatTargetMode::OpenBotChannel { id, .. } => {
                let cnt = state
                    .ob_channels
                    .iter()
                    .find(|c| c.id == *id)
                    .map(|c| c.member_ids.len())
                    .unwrap_or(0);
                format!("OpenBot · {} bots", cnt.max(state.ob_agents.len()))
            }
            ChatTargetMode::OpenBotAgent { .. } => "OpenBot".to_string(),
            ChatTargetMode::LocalAi => String::new(),
        };
        if !badge_txt.is_empty() {
            let bw = (badge_txt.len() as f32 * 5.6 + 14.0).clamp(62.0, 128.0);
            let br = Rect::new(next_x, hdr_y + 1.0, bw, 20.0);
            d2d.fill_rounded_rect(br, 10.0, Color::rgba(139, 92, 246, 0.16));
            d2d.draw_text(
                &badge_txt,
                br,
                &TextStyle::default()
                    .size(9.5)
                    .semibold()
                    .color(Color::rgb(196, 181, 253))
                    .center()
                    .vcenter()
                    .nowrap(),
            );
            next_x = br.right() + 6.0;
        }
        let ref_r = Rect::new(next_x, hdr_y, 24.0, 22.0);
        let rh = hits.register(
            "convo_ob_refresh",
            ref_r,
            CursorKind::Pointer,
            Some("Refresh OpenBot bots, channels & history".to_string()),
            input,
        );
        d2d.fill_rounded_rect(ref_r, 11.0, Color::white(if rh.hovered { 0.14 } else { 0.07 }));
        d2d.draw_icon(
            IconId::Refresh,
            Rect::new(ref_r.center_x() - 5.5, ref_r.center_y() - 5.5, 11.0, 11.0),
            Color::white(if rh.hovered { 0.96 } else { 0.72 }),
            1.9,
            1.0,
        );
        if rh.clicked {
            let cur_mode = state.target_mode.clone();
            let ui = svc.ui.clone();
            svc.rt.spawn_blocking(move || {
                let ws = integrations::read_openbot_workspace();
                ui.send(UiEvent::OpenBotWorkspaceLoaded {
                    agents: ws.agents,
                    channels: ws.channels,
                });
            });
            state.select_openbot_target(cur_mode, svc);
        }
    } else {
        let new_btn_r = Rect::new(next_x, hdr_y, 62.0, 22.0);
        if draw_pill_btn(
            d2d,
            hits,
            "convo_sess_new",
            new_btn_r,
            "+ New",
            false,
            None,
            input,
        ) {
            let _ = session_create(&svc.store, Some(&svc.ui), None);
            state.sessions_open = false;
            state.scroll_pending_bottom = true;
        }
        next_x = new_btn_r.right() + 6.0;

        // Quick switch pill to OpenBot if connected & agents/channels exist
        if settings.openbot_enabled && (!state.ob_agents.is_empty() || !state.ob_channels.is_empty())
        {
            let ob_sw_r = Rect::new(next_x, hdr_y, 78.0, 22.0);
            if draw_pill_btn(
                d2d,
                hits,
                "convo_switch_ob",
                ob_sw_r,
                "OpenBot ↗",
                false,
                Some(Color::rgb(167, 139, 250)),
                input,
            ) {
                if let Some(ch) = state.ob_channels.first().cloned() {
                    state.select_openbot_target(
                        ChatTargetMode::OpenBotChannel {
                            id: ch.id,
                            name: ch.name,
                        },
                        svc,
                    );
                } else if let Some(ag) = state.ob_agents.first().cloned() {
                    state.select_openbot_target(
                        ChatTargetMode::OpenBotAgent {
                            id: ag.id,
                            name: ag.name,
                            thread_id: ag.thread_id,
                        },
                        svc,
                    );
                }
            }
            next_x = ob_sw_r.right() + 6.0;
        }
    }

    let mut resume_clicked = false;
    if !is_ob_mode && !thinking && active_sess.and_then(|s| s.interrupted.as_ref()).is_some() {
        let res_r = Rect::new(next_x, hdr_y, 84.0, 22.0);
        if draw_pill_btn(
            d2d,
            hits,
            "convo_resume_btn",
            res_r,
            "↻ Resume",
            true,
            Some(Color::rgb(56, 189, 248)),
            input,
        ) {
            resume_clicked = true;
        }
    }

    // Message stream viewport
    let area_top = notch_rect.y + 66.0;
    let area = Rect::new(
        notch_rect.x + 16.0,
        area_top,
        notch_rect.w - 32.0,
        (bar.y - att_h - 8.0 - area_top).max(60.0),
    );

    let stable_area_w = (560.0_f32 - 32.0).max(200.0);
    let max_bubble_w = (area.w * 0.80).max(120.0);
    let wrap_bubble_w = (stable_area_w * 0.80).max(max_bubble_w);
    let b_style = TextStyle::default().size(11.5).line_height(15.5);

    if is_ob_mode {
        // ---- OPENBOT MULTI-BOT / CHANNEL MESSAGE STREAM ----
        let msgs: Vec<OpenBotChatMessage> = state
            .ob_messages
            .get(&ob_key)
            .cloned()
            .unwrap_or_default();
        let show_sender_label = matches!(state.target_mode, ChatTargetMode::OpenBotChannel { .. })
            || msgs.iter().any(|m| !m.is_user && !m.sender_name.is_empty());

        let mut bubbles: Vec<(bool, Rect, String, String, String, String)> =
            Vec::with_capacity(msgs.len());
        let mut y_acc = 4.0f32;
        for m in &msgs {
            let clean_txt = if m.is_user {
                m.text.clone()
            } else {
                crate::logic::router::clean_markdown(&m.text)
            };
            let sender_h = if !m.is_user && show_sender_label && !m.sender_name.is_empty() {
                18.0
            } else {
                0.0
            };
            let (tw, th) = d2d.measure_text(&clean_txt, wrap_bubble_w - 26.0, &b_style);
            let name_w = if sender_h > 0.0 {
                (m.sender_name.len() as f32 * 6.5 + 34.0).min(max_bubble_w)
            } else {
                0.0
            };
            let bw = (tw + 28.0).max(name_w).clamp(56.0, max_bubble_w);
            let bh = (th + 14.0 + sender_h).max(28.0 + sender_h);
            let bx = if m.is_user { area.w - bw - 8.0 } else { 0.0 };
            let (av_col, av_seed) = state
                .ob_agents
                .iter()
                .find(|a| {
                    a.id == m.sender_id
                        || a.thread_id == m.sender_id
                        || a.name.eq_ignore_ascii_case(&m.sender_name)
                })
                .map(|a| (a.avatar_color.clone(), a.avatar_seed.clone()))
                .unwrap_or_else(|| (String::new(), m.sender_name.clone()));
            bubbles.push((
                m.is_user,
                Rect::new(area.x + bx, y_acc, bw, bh),
                m.sender_name.clone(),
                clean_txt,
                av_col,
                av_seed,
            ));
            y_acc += bh + 8.0;
        }
        if ob_thinking {
            y_acc += 34.0;
        }
        if !state.ob_error.is_empty() {
            y_acc += 24.0;
        }

        if msgs.len() != state.last_len || ob_thinking != state.last_thinking {
            state.last_len = msgs.len();
            state.last_thinking = ob_thinking;
            state.scroll_pending_bottom = true;
        }
        state.scroll.update_bounds(area.h, y_acc, input);
        if state.scroll_pending_bottom {
            state.scroll.scroll_to_end();
            state.scroll_pending_bottom = false;
        }
        state.scroll.handle_wheel(area, false, input);

        if msgs.is_empty() && !ob_thinking {
            let empty_txt = match &state.target_mode {
                ChatTargetMode::OpenBotChannel { name, .. } => {
                    format!("Channel #{} siap — kirim pesan ke semua bot di channel ini", name)
                }
                ChatTargetMode::OpenBotAgent { name, .. } => {
                    format!("Chat langsung dengan bot OpenBot {}", name)
                }
                ChatTargetMode::LocalAi => String::new(),
            };
            d2d.draw_text(
                &empty_txt,
                area,
                &TextStyle::default()
                    .size(11.5)
                    .color(Color::white(0.38))
                    .center()
                    .vcenter(),
            );
        } else {
            d2d.push_clip_rect(area);
            for (is_user, rel_r, sender, txt, av_col, av_seed) in bubbles {
                let br = Rect::new(
                    rel_r.x,
                    area.y + rel_r.y - state.scroll.offset,
                    rel_r.w,
                    rel_r.h,
                );
                if br.bottom() < area.y || br.y > area.bottom() {
                    continue;
                }
                if is_user {
                    d2d.fill_rounded_rect(br, 12.0, Color::rgba(139, 92, 246, 0.24));
                    d2d.stroke_rounded_rect(br, 12.0, 1.0, Color::rgba(167, 139, 250, 0.34));
                    d2d.draw_text(
                        &txt,
                        br.inset(11.0, 7.0),
                        &b_style.clone().color(Color::white(0.95)),
                    );
                } else {
                    d2d.fill_rounded_rect(br, 12.0, Color::white(0.055));
                    d2d.stroke_rounded_rect(br, 12.0, 1.0, Color::white(0.09));
                    let mut text_top = br.y + 7.0;
                    if show_sender_label && !sender.is_empty() {
                        let sc = if !av_col.is_empty() {
                            Color::from_hex(&av_col)
                        } else {
                            sender_badge_color(&sender)
                        };
                        if !av_col.is_empty() {
                            draw_openbot_avatar(
                                d2d,
                                Rect::new(br.x + 10.0, br.y + 6.5, 14.0, 11.0),
                                &av_col,
                                &av_seed,
                            );
                        } else {
                            d2d.fill_circle(br.x + 15.0, br.y + 12.5, 3.5, sc);
                        }
                        d2d.draw_text(
                            &sender,
                            Rect::new(br.x + 28.0, br.y + 5.0, br.w - 36.0, 15.0),
                            &TextStyle::default()
                                .size(9.8)
                                .semibold()
                                .color(sc)
                                .vcenter()
                                .ellipsis(),
                        );
                        text_top += 18.0;
                    }
                    d2d.draw_text(
                        &txt,
                        Rect::new(br.x + 11.0, text_top, br.w - 22.0, (br.bottom() - text_top - 5.0).max(14.0)),
                        &b_style.clone().color(Color::white(0.92)),
                    );
                }
            }
            if ob_thinking {
                let ty = area.y + y_acc - if state.ob_error.is_empty() { 30.0 } else { 54.0 }
                    - state.scroll.offset;
                let tb = Rect::new(area.x, ty, 138.0, 24.0);
                d2d.fill_rounded_rect(tb, 8.0, Color::rgb(20, 20, 24));
                d2d.stroke_rounded_rect(tb, 8.0, 1.0, Color::rgba(167, 139, 250, 0.32));
                d2d.draw_spinning_box(
                    tb.x + 14.0,
                    tb.center_y(),
                    8.5,
                    input.now_ms,
                    Color::rgb(167, 139, 250),
                );
                d2d.draw_text(
                    "OpenBot membalas...",
                    Rect::new(tb.x + 26.0, tb.y, tb.w - 32.0, tb.h),
                    &TextStyle::default()
                        .size(10.0)
                        .color(Color::white(0.76))
                        .vcenter(),
                );
            }
            if !state.ob_error.is_empty() {
                let ey = area.y + y_acc - 22.0 - state.scroll.offset;
                d2d.draw_text(
                    &state.ob_error,
                    Rect::new(area.x, ey, area.w, 18.0),
                    &TextStyle::default()
                        .size(10.0)
                        .color(Color::rgb(248, 113, 113))
                        .ellipsis(),
                );
            }
            d2d.pop_clip_rect();
            state.scroll.draw_v_bar(d2d, area, input);
        }
    } else {
        // ---- LOCAL SELABAR AI MESSAGE STREAM ----
        let mut bubbles: Vec<(bool, Rect, &str, &str, Option<bool>)> =
            Vec::with_capacity(entries.len());
        let mut y_acc = 4.0f32;
        for e in entries {
            let is_user = e.role == "user";
            if !is_user && !e.cmd.is_empty() {
                y_acc += 26.0;
            }
            let (tw, th) = d2d.measure_text(&e.text, wrap_bubble_w - 26.0, &b_style);
            let bw = (tw + 28.0).clamp(48.0, max_bubble_w);
            let bh = (th + 14.0).max(28.0);
            let bx = if is_user { area.w - bw - 8.0 } else { 0.0 };
            bubbles.push((
                is_user,
                Rect::new(area.x + bx, y_acc, bw, bh),
                &e.text,
                &e.cmd,
                e.cmd_ok,
            ));
            y_acc += bh + 8.0;
        }
        if thinking {
            y_acc += 34.0;
        }

        if entries.len() != state.last_len
            || thinking != state.last_thinking
            || live_cmd != state.last_live_cmd
        {
            state.last_len = entries.len();
            state.last_thinking = thinking;
            state.last_live_cmd = live_cmd.to_string();
            state.scroll_pending_bottom = true;
        }

        state.scroll.update_bounds(area.h, y_acc, input);
        if state.scroll_pending_bottom {
            state.scroll.scroll_to_end();
            state.scroll_pending_bottom = false;
        }
        state.scroll.handle_wheel(area, false, input);

        if entries.is_empty() && !thinking {
            d2d.draw_text(
                "Start a conversation or type /help",
                area,
                &TextStyle::default()
                    .size(12.0)
                    .color(Color::white(0.32))
                    .center()
                    .vcenter(),
            );
        } else {
            d2d.push_clip_rect(area);
            for (is_user, rel_r, txt, cmd, cmd_ok) in bubbles {
                let br = Rect::new(
                    rel_r.x,
                    area.y + rel_r.y - state.scroll.offset,
                    rel_r.w,
                    rel_r.h,
                );
                if !is_user && !cmd.is_empty() {
                    let pr = Rect::new(
                        area.x,
                        br.y - 26.0,
                        max_bubble_w.min(area.w - 16.0),
                        22.0,
                    );
                    if pr.bottom() >= area.y && pr.y <= area.bottom() {
                        d2d.fill_rounded_rect(pr, 8.0, Color::rgb(20, 20, 24));
                        d2d.stroke_rounded_rect(pr, 8.0, 1.0, Color::white(0.08));
                        d2d.draw_text(
                            &format!("$ {}", cmd),
                            Rect::new(pr.x + 8.0, pr.y, pr.w - 72.0, pr.h),
                            &TextStyle::default()
                                .size(10.0)
                                .mono()
                                .color(Color::white(0.84))
                                .vcenter()
                                .ellipsis(),
                        );
                        let ok_flag = cmd_ok.unwrap_or(true);
                        d2d.draw_text(
                            if ok_flag { "✓ Done" } else { "× Failed" },
                            Rect::new(pr.right() - 62.0, pr.y, 54.0, pr.h),
                            &TextStyle::default()
                                .size(10.0)
                                .semibold()
                                .color(if ok_flag {
                                    Color::rgb(52, 211, 153)
                                } else {
                                    Color::rgb(248, 113, 113)
                                })
                                .right()
                                .vcenter(),
                        );
                    }
                }
                if br.bottom() < area.y || br.y > area.bottom() {
                    continue;
                }
                if is_user {
                    d2d.fill_rounded_rect(br, 12.0, Color::white(0.11));
                    d2d.stroke_rounded_rect(br, 12.0, 1.0, Color::white(0.08));
                } else {
                    d2d.fill_rounded_rect(br, 12.0, Color::white(0.045));
                    d2d.stroke_rounded_rect(br, 12.0, 1.0, Color::white(0.09));
                }
                d2d.draw_text(
                    txt,
                    br.inset(11.0, 7.0),
                    &b_style.clone().color(Color::white(0.92)),
                );
            }

            if thinking {
                let ty = area.y + y_acc - 30.0 - state.scroll.offset;
                if !live_cmd.is_empty() {
                    let pr = Rect::new(area.x, ty, max_bubble_w.min(area.w - 16.0), 24.0);
                    d2d.fill_rounded_rect(pr, 8.0, Color::rgb(20, 20, 24));
                    d2d.stroke_rounded_rect(pr, 8.0, 1.0, Color::white(0.09));
                    let cmd_right_pad = if live_running { 36.0 } else { 86.0 };
                    d2d.draw_text(
                        &format!("$ {}", live_cmd),
                        Rect::new(pr.x + 8.0, pr.y, pr.w - cmd_right_pad, pr.h),
                        &TextStyle::default()
                            .size(10.0)
                            .mono()
                            .color(Color::white(0.86))
                            .vcenter()
                            .ellipsis(),
                    );
                    if live_running {
                        d2d.draw_spinning_box(
                            pr.right() - 15.0,
                            pr.center_y(),
                            8.5,
                            input.now_ms,
                            Color::rgb(251, 191, 36),
                        );
                    } else {
                        let (st_lbl, st_col) = if live_ok.unwrap_or(true) {
                            ("✓ Done", Color::rgb(52, 211, 153))
                        } else {
                            ("× Failed", Color::rgb(248, 113, 113))
                        };
                        d2d.draw_text(
                            st_lbl,
                            Rect::new(pr.right() - 78.0, pr.y, 70.0, pr.h),
                            &TextStyle::default()
                                .size(10.0)
                                .semibold()
                                .color(st_col)
                                .right()
                                .vcenter(),
                        );
                    }
                } else {
                    let tb = Rect::new(area.x, ty, 96.0, 24.0);
                    d2d.fill_rounded_rect(tb, 8.0, Color::rgb(20, 20, 24));
                    d2d.stroke_rounded_rect(tb, 8.0, 1.0, Color::white(0.09));
                    d2d.draw_spinning_box(
                        tb.x + 14.0,
                        tb.center_y(),
                        8.5,
                        input.now_ms,
                        Color::rgb(251, 191, 36),
                    );
                    d2d.draw_text(
                        "Thinking",
                        Rect::new(tb.x + 26.0, tb.y, tb.w - 34.0, tb.h),
                        &TextStyle::default()
                            .size(10.5)
                            .color(Color::white(0.68))
                            .vcenter(),
                    );
                }
            }
            d2d.pop_clip_rect();
            state.scroll.draw_v_bar(d2d, area, input);
        }
    }

    // Bottom composer bar (special clean channel bar when viewing an OpenBot channel)
    let mut act_submitted = false;
    let mut can_send = false;
    let mut stop_mode = false;
    let mut sh_clicked = false;
    let mut resume_clicked_guard = resume_clicked;

    if is_ob_channel {
        let ch_bar = Rect::new(
            notch_rect.x + 16.0,
            notch_rect.bottom() - 46.0,
            full_bar_w,
            34.0,
        );
        d2d.fill_rounded_rect(ch_bar, 12.0, Color::rgba(139, 92, 246, 0.10));
        d2d.stroke_rounded_rect(ch_bar, 12.0, 1.0, Color::rgba(167, 139, 250, 0.24));

        // Quick 1-click switch pills for channel's bots + Buka OpenBot button
        let open_w = 104.0;
        let mut bx = ch_bar.x + 6.0;
        let bots_clone = state.ob_agents.clone();
        for (bi, ag) in bots_clone.iter().take(2).enumerate() {
            let chip_w = 98.0_f32;
            if bx + chip_w + 6.0 > ch_bar.right() - open_w - 8.0 {
                break;
            }
            let chip_r = Rect::new(bx, ch_bar.center_y() - 11.0, chip_w, 22.0);
            let ch = hits.register(
                &format!("convo_ch_dm_{}", bi),
                chip_r,
                CursorKind::Pointer,
                Some(format!("Chat langsung ke bot {} (tanpa nyampah ke DM lain)", ag.name)),
                input,
            );
            d2d.fill_rounded_rect(chip_r, 11.0, Color::white(if ch.hovered { 0.14 } else { 0.08 }));
            draw_openbot_avatar(
                d2d,
                Rect::new(chip_r.x + 6.0, chip_r.center_y() - 5.0, 13.0, 10.0),
                &ag.avatar_color,
                &ag.avatar_seed,
            );
            d2d.draw_text(
                &ag.name,
                Rect::new(chip_r.x + 22.0, chip_r.y, chip_r.w - 28.0, chip_r.h),
                &TextStyle::default()
                    .size(10.0)
                    .semibold()
                    .color(Color::white(0.92))
                    .vcenter()
                    .ellipsis(),
            );
            if ch.clicked {
                state.select_openbot_target(
                    ChatTargetMode::OpenBotAgent {
                        id: ag.id.clone(),
                        name: ag.name.clone(),
                        thread_id: ag.thread_id.clone(),
                    },
                    svc,
                );
            }
            bx += chip_w + 5.0;
        }
        let note_w = (ch_bar.right() - open_w - 10.0 - bx).max(0.0);
        if note_w > 70.0 {
            d2d.draw_text(
                "Sync channel (chat channel langsung di OpenBot)",
                Rect::new(bx + 2.0, ch_bar.y, note_w, ch_bar.h),
                &TextStyle::default()
                    .size(9.5)
                    .color(Color::white(0.56))
                    .vcenter()
                    .ellipsis(),
            );
        }
        if draw_pill_btn(
            d2d,
            hits,
            "convo_open_openbot",
            Rect::new(ch_bar.right() - open_w - 5.0, ch_bar.center_y() - 11.0, open_w, 22.0),
            "Buka OpenBot ↗",
            true,
            Some(Color::rgb(139, 92, 246)),
            input,
        ) {
            integrations::focus_or_launch_openbot();
        }
    } else {
        let comp_circle = Rect::new(bar.x, bar.bottom() - 29.0, 26.0, 26.0);
        d2d.fill_circle(
            comp_circle.center_x(),
            comp_circle.center_y(),
            13.0,
            Color::white(0.07),
        );
        comp_state.mood = if effective_thinking {
            CompanionMood::Think
        } else if voice_live {
            CompanionMood::Speaking
        } else {
            CompanionMood::Idle
        };
        let comp_clicked = comp_renderer.draw(
            d2d,
            hits,
            "convo_mini_comp",
            comp_circle,
            22.0,
            &settings.avatar,
            settings.accent_hex(),
            custom_photo,
            comp_state,
            input,
        );
        CompanionRenderer::cycle_avatar_on_click(
            comp_clicked,
            settings,
            custom_photo,
            &svc.store,
            &svc.ui,
        );

        let inp_x = comp_circle.right() + 8.0;
        let inp_r = Rect::new(inp_x, bar.y, (bar.right() - inp_x).max(60.0), inp_h);
        if !state.attachments.is_empty() && !is_ob_mode {
            let chip_strip = Rect::new(inp_r.x, inp_r.y - 30.0, inp_r.w, 22.0);
            draw_attachment_chips(
                d2d,
                hits,
                "convo_att",
                chip_strip,
                &mut state.attachments,
                input,
            );
        }

        let mut cap_style = TextInputStyle::capsule(inp_h);
        if inp_h > 38.0 {
            cap_style.radius = 13.0;
        }
        let is_mic_recording = voice_live && svc.voice.is_recording();
        let mic_w = if is_mic_recording { 50.0 } else { 22.0 };
        cap_style.pad_right = if is_mic_recording { 86.0 } else { 62.0 };
        let placeholder = match &state.target_mode {
            ChatTargetMode::OpenBotAgent { name, .. } if settings.openbot_enabled => {
                format!("Tanya {} (OpenBot)...", name)
            }
            _ => "Message or /help...".to_string(),
        };
        let act = state.input.draw_styled(
            d2d,
            hits,
            "convo_inp",
            inp_r,
            &placeholder,
            false,
            Some(inp_txt_st),
            &cap_style,
            input,
        );
        act_submitted = act.submitted;
        if !act.pasted_attachments.is_empty() && !is_ob_mode {
            append_unique_attachments(&mut state.attachments, act.pasted_attachments, 6);
        }

        let mic_r = Rect::new(inp_r.right() - 30.0 - mic_w, inp_r.bottom() - 27.0, mic_w, 22.0);
        let mh = hits.register(
            "convo_mic_btn",
            mic_r,
            CursorKind::Pointer,
            Some(if is_mic_recording {
                "Stop Live Voice (Esc)".to_string()
            } else {
                format!("Live Voice AI ({})", settings.hotkey_voice)
            }),
            input,
        );
        if is_mic_recording {
            let em = Color::rgb(52, 211, 153);
            d2d.fill_rounded_rect(
                mic_r,
                11.0,
                em.with_alpha(if mh.hovered { 0.28 } else { 0.18 }),
            );
            d2d.stroke_rounded_rect(mic_r, 11.0, 1.0, em.with_alpha(0.55));
            d2d.draw_icon(
                IconId::Mic,
                Rect::new(mic_r.x + 5.5, mic_r.center_y() - 5.5, 11.0, 11.0),
                em,
                2.0,
                1.0,
            );
            crate::ui::widgets::draw_mic_spectrum(
                d2d,
                Rect::new(mic_r.x + 19.0, mic_r.center_y() - 6.0, 25.0, 12.0),
                &voice_rms,
                true,
                em,
            );
        } else {
            d2d.fill_circle(
                mic_r.center_x(),
                mic_r.center_y(),
                11.0,
                Color::white(if mh.hovered { 0.16 } else { 0.08 }),
            );
            d2d.draw_icon(
                IconId::Mic,
                Rect::new(mic_r.center_x() - 5.5, mic_r.center_y() - 5.5, 11.0, 11.0),
                Color::white(if mh.hovered { 0.96 } else { 0.72 }),
                2.0,
                1.0,
            );
        }
        if mh.clicked {
            if is_mic_recording {
                svc.stop_all_voice();
                svc.ui.send(UiEvent::VoiceLiveActive(false));
            } else {
                executor::start_voice_session(svc.clone(), PttMode::Command, true);
            }
            return;
        }

        can_send = !state.input.text.trim().is_empty()
            || (!is_ob_mode && !state.attachments.is_empty());
        let send_r = Rect::new(inp_r.right() - 27.0, inp_r.bottom() - 27.0, 22.0, 22.0);
        stop_mode = effective_thinking && !can_send;
        let sh = hits.register(
            if stop_mode {
                "convo_stop_btn"
            } else {
                "convo_send_btn"
            },
            send_r,
            CursorKind::Pointer,
            Some(
                if stop_mode {
                    "Stop AI execution"
                } else {
                    "Send message"
                }
                .to_string(),
            ),
            input,
        );
        sh_clicked = sh.clicked;
        if stop_mode {
            d2d.fill_circle(
                send_r.center_x(),
                send_r.center_y(),
                11.0,
                Color::rgba(248, 113, 113, if sh.hovered { 0.30 } else { 0.20 }),
            );
            d2d.fill_rounded_rect(
                Rect::new(send_r.center_x() - 4.0, send_r.center_y() - 4.0, 8.0, 8.0),
                2.0,
                Color::rgb(248, 113, 113),
            );
            if sh.clicked {
                svc.convo_ctrl.cancel_active(&svc.approval, &svc.pipe);
                svc.ui.send(UiEvent::ConvoThinking(false));
                state.ob_thinking_key = None;
            }
        } else {
            d2d.fill_circle(
                send_r.center_x(),
                send_r.center_y(),
                11.0,
                if can_send {
                    if is_ob_mode {
                        Color::rgb(167, 139, 250)
                    } else {
                        Color::white(if sh.hovered { 1.0 } else { 0.92 })
                    }
                } else {
                    Color::white(if sh.hovered { 0.24 } else { 0.14 })
                },
            );
            d2d.draw_icon(
                IconId::ArrowUp,
                Rect::new(send_r.center_x() - 6.0, send_r.center_y() - 6.0, 12.0, 12.0),
                if can_send {
                    Color::rgb(11, 11, 13)
                } else {
                    Color::white(0.76)
                },
                2.1,
                1.0,
            );
        }
    }
    let _ = &mut resume_clicked_guard;

    let spawn_chat_run = |state: &mut ConvoTabState,
                          svc: &BackendServices,
                          target_sid: String,
                          prompt: String,
                          atts: Vec<PastedAttachment>| {
        state.next_run_id += 1;
        let rid = state.next_run_id;
        let cancel = svc.convo_ctrl.start_run(rid, &svc.approval, &svc.pipe);
        let svc_c = svc.clone();
        svc.ui.send(UiEvent::ConvoThinking(true));
        let cancel_c = cancel.clone();
        let jh = svc.rt.spawn(async move {
            let res = executor::handle_text_command_for_session(
                &svc_c,
                &prompt,
                &atts,
                true,
                RouterSurface::Conversation,
                Some(target_sid.clone()),
                Some(cancel_c.clone()),
            )
            .await;
            if !cancel_c.load(Ordering::Relaxed) {
                if !res.text.trim().is_empty() {
                    convo_remember_in_session(
                        &svc_c.store,
                        Some(&svc_c.ui),
                        Some(&target_sid),
                        "assistant",
                        &res.text,
                        &res.cmd,
                        res.cmd_ok,
                    );
                }
                svc_c.ui.send(UiEvent::ConvoThinking(false));
            }
            svc_c.convo_ctrl.finish_run(rid);
        });
        svc.convo_ctrl.attach_abort(rid, jh.abort_handle());
    };

    if resume_clicked {
        state.sessions_open = false;
        state.scroll_pending_bottom = true;
        let target_sid = if active_session_id.trim().is_empty() {
            resolve_store_active_id(&svc.store)
        } else {
            active_session_id.to_string()
        };
        convo_remember_in_session(
            &svc.store,
            Some(&svc.ui),
            Some(&target_sid),
            "user",
            "lanjutin",
            "",
            None,
        );
        spawn_chat_run(state, svc, target_sid, "lanjutin".to_string(), Vec::new());
    } else if !stop_mode && (act_submitted || sh_clicked) && can_send {
        let raw_msg = state.input.text.trim().to_string();
        let atts = std::mem::take(&mut state.attachments);
        state.input.clear();
        state.sessions_open = false;
        state.scroll_pending_bottom = true;

        if is_ob_mode {
            state.ob_error.clear();
            let target_key = state.target_mode.key();
            if let ChatTargetMode::OpenBotAgent { id, name, .. } = state.target_mode.clone() {
                let now_id = format!("u-{}", crate::state::now_unix_ms());
                state
                    .ob_messages
                    .entry(target_key.clone())
                    .or_default()
                    .push(OpenBotChatMessage {
                        id: now_id,
                        is_user: true,
                        sender_id: "user".to_string(),
                        sender_name: "You".to_string(),
                        text: raw_msg.clone(),
                        created_at: String::new(),
                    });

                state.next_run_id += 1;
                let rid = state.next_run_id;
                let cancel = svc.convo_ctrl.start_run(rid, &svc.approval, &svc.pipe);
                state.ob_thinking_key = Some(target_key.clone());

                let svc_c = svc.clone();
                let cancel_c = cancel.clone();
                let jh = svc.rt.spawn(async move {
                    let res = integrations::run_openbot_task_for_agent(
                        &svc_c.store,
                        Some(&id),
                        &raw_msg,
                        Some(&cancel_c),
                    )
                    .await;
                    if !cancel_c.load(Ordering::Relaxed) {
                        match res {
                            Ok(reply) => {
                                let clean_reply = crate::logic::router::clean_markdown(&reply);
                                svc_c.ui.send(UiEvent::OpenBotReplyArrived {
                                    target_key: target_key.clone(),
                                    message: OpenBotChatMessage {
                                        id: format!("a-{}", crate::state::now_unix_ms()),
                                        is_user: false,
                                        sender_id: id,
                                        sender_name: name,
                                        text: clean_reply,
                                        created_at: String::new(),
                                    },
                                });
                                svc_c.ui.send(UiEvent::OpenBotTurnFinished {
                                    target_key,
                                    error: None,
                                });
                            }
                            Err(err) => {
                                svc_c.ui.send(UiEvent::OpenBotTurnFinished {
                                    target_key,
                                    error: Some(err),
                                });
                            }
                        }
                    }
                    svc_c.convo_ctrl.finish_run(rid);
                });
                svc.convo_ctrl.attach_abort(rid, jh.abort_handle());
            }
        } else {
            let target_sid = if active_session_id.trim().is_empty() {
                resolve_store_active_id(&svc.store)
            } else {
                active_session_id.to_string()
            };
            if !atts.is_empty() {
                let prompt = if raw_msg.is_empty() {
                    "Analisis lampiran ini.".to_string()
                } else {
                    raw_msg.clone()
                };
                let sum = executor::format_attachment_summary(&atts);
                let user_log = if raw_msg.is_empty() {
                    sum
                } else {
                    format!("{} {}", sum, raw_msg)
                };
                convo_remember_in_session(
                    &svc.store,
                    Some(&svc.ui),
                    Some(&target_sid),
                    "user",
                    &user_log,
                    "",
                    None,
                );
                spawn_chat_run(state, svc, target_sid, prompt, atts);
            } else {
                match harness::parse(&raw_msg) {
                    ParsedInput::Command { name, args } => {
                        if name == "new" || name == "baru" {
                            let title = args.trim();
                            let _ = session_create(
                                &svc.store,
                                Some(&svc.ui),
                                if title.is_empty() { None } else { Some(title) },
                            );
                        } else {
                            convo_remember_in_session(
                                &svc.store,
                                Some(&svc.ui),
                                Some(&target_sid),
                                "user",
                                &raw_msg,
                                "",
                                None,
                            );
                            let svc_c = svc.clone();
                            svc.rt.spawn(async move {
                                let out = harness::run_command(&svc_c, &name, &args).await;
                                if !out.trim().is_empty() {
                                    convo_remember_in_session(
                                        &svc_c.store,
                                        Some(&svc_c.ui),
                                        Some(&target_sid),
                                        "assistant",
                                        &out,
                                        "",
                                        None,
                                    );
                                }
                            });
                        }
                    }
                    ParsedInput::Chat { text } => {
                        convo_remember_in_session(
                            &svc.store,
                            Some(&svc.ui),
                            Some(&target_sid),
                            "user",
                            &text,
                            "",
                            None,
                        );
                        spawn_chat_run(state, svc, target_sid, text, Vec::new());
                    }
                }
            }
        }
    }

    // Floating Target / Session Selector Dropdown with liquid spring morph out of `sess_btn_r`
    {
        let target = if state.sessions_open { 1.0f32 } else { 0.0f32 };
        let dt = input.dt.clamp(0.001, 0.033);
        let force = (target - state.sessions_anim) * 340.0;
        let damp = state.sessions_vel * 24.0;
        state.sessions_vel += (force - damp) * dt;
        state.sessions_anim += state.sessions_vel * dt;
        if (target - state.sessions_anim).abs() < 0.004 && state.sessions_vel.abs() < 0.03 {
            state.sessions_anim = target;
            state.sessions_vel = 0.0;
        }
    }

    if state.sessions_anim > 0.015 {
        let show_ob = settings.openbot_enabled
            && (!state.ob_channels.is_empty() || !state.ob_agents.is_empty());
        let ob_rows = if show_ob {
            (if !state.ob_channels.is_empty() {
                1 + state.ob_channels.len()
            } else {
                0
            }) + (if !state.ob_agents.is_empty() {
                1 + state.ob_agents.len()
            } else {
                0
            }) + 1 // "SelaBar AI" section label
        } else {
            0
        };
        let total_rows = ob_rows + sessions.len();
        let target_h = (total_rows as f32 * 28.0 + 12.0).clamp(48.0, 198.0);
        let target_r = Rect::new(notch_rect.x + 16.0, notch_rect.y + 66.0, 292.0, target_h);

        let morph = state.sessions_anim.clamp(0.0, 1.05);
        let alpha = state.sessions_anim.clamp(0.0, 1.0);
        // Liquid spring morph from `sess_btn_r` capsule into full session drawer
        let cur_w = (sess_btn_r.w + (target_r.w - sess_btn_r.w) * morph).max(sess_btn_r.w);
        let cur_h = (sess_btn_r.h + (target_r.h - sess_btn_r.h) * morph).max(sess_btn_r.h);
        let cur_x = sess_btn_r.x + (target_r.x - sess_btn_r.x) * alpha;
        let cur_y = sess_btn_r.y + 4.0 + (target_r.y - (sess_btn_r.y + 4.0)) * alpha;
        let drop_r = Rect::new(cur_x, cur_y, cur_w, cur_h);
        let drop_rad = 11.0 + 3.0 * alpha;

        if state.sessions_open
            && input.left_pressed
            && !target_r.contains(input.mouse_x, input.mouse_y)
            && !sess_btn_r.contains(input.mouse_x, input.mouse_y)
        {
            state.sessions_open = false;
        }

        // Liquid glass surface + subtle top highlight
        d2d.fill_rounded_rect(drop_r, drop_rad, Color::rgba(16, 17, 22, 0.96 * alpha));
        let top_glint = Rect::new(drop_r.x + 8.0, drop_r.y + 1.0, (drop_r.w - 16.0).max(8.0), 14.0);
        d2d.fill_linear_rounded_rect(
            top_glint,
            7.0,
            (top_glint.x, top_glint.y),
            (top_glint.x, top_glint.bottom()),
            &[
                (0.0, Color::white(0.11 * alpha)),
                (1.0, Color::white(0.0)),
            ],
        );
        d2d.stroke_rounded_rect(drop_r, drop_rad, 1.0, Color::white(0.18 * alpha));

        let inner_drop = drop_r.inset(6.0, 5.0);
        let content_h = (total_rows as f32) * 28.0;
        state
            .sessions_scroll
            .update_bounds(inner_drop.h, content_h, input);
        if state.sessions_open {
            state.sessions_scroll.handle_wheel(inner_drop, false, input);
        }

        let pushed_op = if alpha < 0.99 {
            d2d.push_opacity_layer(drop_r, alpha)
        } else {
            false
        };
        d2d.push_clip_rect(inner_drop);
        let mut cy = inner_drop.y - state.sessions_scroll.offset - (1.0 - alpha) * 10.0;

        if show_ob {
            if !state.ob_channels.is_empty() {
                if cy + 20.0 >= inner_drop.y && cy <= inner_drop.bottom() {
                    d2d.draw_text(
                        "OPENBOT CHANNELS",
                        Rect::new(inner_drop.x + 8.0, cy + 4.0, inner_drop.w - 16.0, 18.0),
                        &TextStyle::default()
                            .size(9.0)
                            .bold()
                            .color(Color::rgba(196, 181, 253, 0.72))
                            .vcenter(),
                    );
                }
                cy += 22.0;
                let channels_clone = state.ob_channels.clone();
                for (ci, ch) in channels_clone.iter().enumerate() {
                    let row_r = Rect::new(inner_drop.x, cy, inner_drop.w, 26.0);
                    cy += 28.0;
                    if row_r.bottom() < inner_drop.y || row_r.y > inner_drop.bottom() {
                        continue;
                    }
                    let is_act = matches!(
                        &state.target_mode,
                        ChatTargetMode::OpenBotChannel { id, .. } if id == &ch.id
                    );
                    let rh = hits.register(
                        &format!("convo_ob_ch_{}", ci),
                        row_r,
                        CursorKind::Pointer,
                        Some(format!("Channel #{} ({} bots)", ch.name, ch.member_ids.len())),
                        input,
                    );
                    if is_act || rh.hovered {
                        d2d.fill_rounded_rect(
                            row_r,
                            8.0,
                            Color::rgba(139, 92, 246, if is_act { 0.24 } else { 0.12 }),
                        );
                    }
                    // Dual overlapping Bloub avatars like OpenBot channel avatar
                    let pairs: Vec<(String, String)> = ch
                        .member_ids
                        .iter()
                        .take(2)
                        .filter_map(|mid| {
                            state
                                .ob_agents
                                .iter()
                                .find(|a| a.id == *mid)
                                .map(|a| (a.avatar_color.clone(), a.avatar_seed.clone()))
                        })
                        .collect();
                    let fallback_pairs: Vec<(String, String)> = if pairs.is_empty() {
                        state
                            .ob_agents
                            .iter()
                            .take(2)
                            .map(|a| (a.avatar_color.clone(), a.avatar_seed.clone()))
                            .collect()
                    } else {
                        pairs
                    };
                    let pref: Vec<(&str, &str)> = fallback_pairs
                        .iter()
                        .map(|(c, s)| (c.as_str(), s.as_str()))
                        .collect();
                    draw_openbot_channel_avatar(
                        d2d,
                        Rect::new(row_r.x + 6.0, row_r.center_y() - 7.0, 16.0, 14.0),
                        &pref,
                    );
                    d2d.draw_text(
                        &format!("# {}", ch.name),
                        Rect::new(row_r.x + 26.0, row_r.y, row_r.w - 76.0, row_r.h),
                        &TextStyle::default()
                            .size(11.0)
                            .semibold()
                            .color(Color::white(if is_act { 0.98 } else { 0.86 }))
                            .vcenter()
                            .ellipsis(),
                    );
                    d2d.draw_text(
                        &format!("{} bots", ch.member_ids.len()),
                        Rect::new(row_r.right() - 48.0, row_r.y, 42.0, row_r.h),
                        &TextStyle::default()
                            .size(9.5)
                            .color(Color::white(0.46))
                            .right()
                            .vcenter(),
                    );
                    if rh.clicked {
                        state.select_openbot_target(
                            ChatTargetMode::OpenBotChannel {
                                id: ch.id.clone(),
                                name: ch.name.clone(),
                            },
                            svc,
                        );
                        state.sessions_open = false;
                        break;
                    }
                }
            }

            if !state.ob_agents.is_empty() {
                if cy + 20.0 >= inner_drop.y && cy <= inner_drop.bottom() {
                    d2d.draw_text(
                        "OPENBOT BOTS",
                        Rect::new(inner_drop.x + 8.0, cy + 4.0, inner_drop.w - 16.0, 18.0),
                        &TextStyle::default()
                            .size(9.0)
                            .bold()
                            .color(Color::rgba(196, 181, 253, 0.72))
                            .vcenter(),
                    );
                }
                cy += 22.0;
                let agents_clone = state.ob_agents.clone();
                for (ai, ag) in agents_clone.iter().enumerate() {
                    let row_r = Rect::new(inner_drop.x, cy, inner_drop.w, 26.0);
                    cy += 28.0;
                    if row_r.bottom() < inner_drop.y || row_r.y > inner_drop.bottom() {
                        continue;
                    }
                    let is_act = matches!(
                        &state.target_mode,
                        ChatTargetMode::OpenBotAgent { id, .. } if id == &ag.id
                    );
                    let rh = hits.register(
                        &format!("convo_ob_ag_{}", ai),
                        row_r,
                        CursorKind::Pointer,
                        Some(format!("{} ({})", ag.name, ag.model)),
                        input,
                    );
                    if is_act || rh.hovered {
                        d2d.fill_rounded_rect(
                            row_r,
                            8.0,
                            Color::rgba(139, 92, 246, if is_act { 0.24 } else { 0.12 }),
                        );
                    }
                    draw_openbot_avatar(
                        d2d,
                        Rect::new(row_r.x + 6.0, row_r.center_y() - 6.0, 15.0, 12.0),
                        &ag.avatar_color,
                        &ag.avatar_seed,
                    );
                    d2d.draw_text(
                        &ag.name,
                        Rect::new(row_r.x + 25.0, row_r.y, row_r.w - 95.0, row_r.h),
                        &TextStyle::default()
                            .size(11.0)
                            .color(Color::white(if is_act { 0.98 } else { 0.84 }))
                            .vcenter()
                            .ellipsis(),
                    );
                    if !ag.model.is_empty() {
                        d2d.draw_text(
                            &ag.model,
                            Rect::new(row_r.right() - 68.0, row_r.y, 62.0, row_r.h),
                            &TextStyle::default()
                                .size(9.0)
                                .color(Color::white(0.40))
                                .right()
                                .vcenter()
                                .ellipsis(),
                        );
                    }
                    if rh.clicked {
                        state.select_openbot_target(
                            ChatTargetMode::OpenBotAgent {
                                id: ag.id.clone(),
                                name: ag.name.clone(),
                                thread_id: ag.thread_id.clone(),
                            },
                            svc,
                        );
                        state.sessions_open = false;
                        break;
                    }
                }
            }

            if cy + 20.0 >= inner_drop.y && cy <= inner_drop.bottom() {
                d2d.draw_text(
                    "SELABAR AI SESSIONS",
                    Rect::new(inner_drop.x + 8.0, cy + 4.0, inner_drop.w - 16.0, 18.0),
                    &TextStyle::default()
                        .size(9.0)
                        .bold()
                        .color(Color::white(0.46))
                        .vcenter(),
                );
            }
            cy += 22.0;
        }

        for (i, s) in sessions.iter().enumerate() {
            let row_r = Rect::new(inner_drop.x, cy, inner_drop.w, 26.0);
            cy += 28.0;
            if row_r.bottom() < inner_drop.y || row_r.y > inner_drop.bottom() {
                continue;
            }
            let is_active = !is_ob_mode && s.id == active_session_id;
            let del_r = Rect::new(row_r.right() - 24.0, row_r.y + 3.0, 20.0, 20.0);
            let dh = hits.register(
                &format!("convo_sess_del_{}", i),
                del_r,
                CursorKind::Pointer,
                Some("Delete this session".to_string()),
                input,
            );
            let pick_r = Rect::new(row_r.x, row_r.y, (row_r.w - 26.0).max(40.0), row_r.h);
            let rh = hits.register(
                &format!("convo_sess_row_{}", i),
                pick_r,
                CursorKind::Pointer,
                Some(s.title.clone()),
                input,
            );

            if is_active || rh.hovered {
                d2d.fill_rounded_rect(
                    row_r,
                    8.0,
                    Color::white(if is_active { 0.13 } else { 0.07 }),
                );
            }
            if is_active {
                d2d.fill_circle(row_r.x + 10.0, row_r.center_y(), 3.0, Color::rgb(52, 211, 153));
            } else if s.interrupted.is_some() {
                d2d.fill_circle(row_r.x + 10.0, row_r.center_y(), 3.0, Color::rgb(251, 191, 36));
            }

            let meta_w = if !s.entries.is_empty() { 32.0 } else { 0.0 };
            d2d.draw_text(
                &s.title,
                Rect::new(row_r.x + 19.0, row_r.y, (pick_r.w - 22.0 - meta_w).max(40.0), row_r.h),
                &TextStyle::default()
                    .size(11.0)
                    .color(Color::white(if is_active { 0.96 } else { 0.80 }))
                    .vcenter()
                    .ellipsis(),
            );
            if !s.entries.is_empty() {
                d2d.draw_text(
                    &format!("({})", s.entries.len()),
                    Rect::new(pick_r.right() - 30.0, row_r.y, 28.0, row_r.h),
                    &TextStyle::default()
                        .size(9.5)
                        .color(Color::white(0.42))
                        .right()
                        .vcenter(),
                );
            }

            d2d.fill_circle(
                del_r.center_x(),
                del_r.center_y(),
                8.5,
                Color::white(if dh.hovered { 0.14 } else { 0.0 }),
            );
            d2d.draw_text(
                "×",
                del_r,
                &TextStyle::default()
                    .size(12.5)
                    .color(if dh.hovered {
                        Color::rgb(248, 113, 113)
                    } else {
                        Color::white(0.45)
                    })
                    .center()
                    .vcenter(),
            );

            if dh.clicked {
                let _ = session_delete(&svc.store, Some(&svc.ui), &s.id);
                state.scroll_pending_bottom = true;
                break;
            }
            if rh.clicked {
                state.target_mode = ChatTargetMode::LocalAi;
                let _ = session_switch(&svc.store, Some(&svc.ui), &s.id);
                state.sessions_open = false;
                state.scroll_pending_bottom = true;
                break;
            }
        }
        d2d.pop_clip_rect();
        if pushed_op {
            d2d.pop_layer();
        }
        if state.sessions_open && alpha > 0.7 {
            state.sessions_scroll.draw_v_bar(d2d, inner_drop, input);
        }
    }
}

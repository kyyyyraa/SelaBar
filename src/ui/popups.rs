use crate::backend::{approval_gate, clipboard, ocr, screenshot, system, translate, BackendServices};
use crate::events::{
    ApprovalRequest, MeetingLink, NotifPayload, PrivacySnapshot, ScheduleProposal,
    StepProgress, UiEvent, VoiceStepStatus,
};
use crate::logic::ask;
use crate::logic::executor;
use crate::state::{now_unix_ms, InterruptedCheckpoint, ReminderItem, Settings};
use crate::ui::companion::{CompanionMood, CompanionRenderer, CompanionState};
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::widgets::{
    append_unique_attachments, draw_attachment_chips, draw_icon_btn, draw_pill_btn, CursorKind,
    HitRegistry, ScrollState, TextInputState, TextInputStyle, UiInput,
};
use regex::Regex;
use std::f32::consts::PI;
use std::sync::OnceLock;

#[derive(Debug, Clone, Default)]
pub enum PopupState {
    #[default]
    None,
    Ask {
        run_id: u64,
        query: String,
        loading: bool,
        ok: bool,
        answer: String,
        proposal: Option<ScheduleProposal>,
        proposal_saved: bool,
        harness_cmd: String,
        harness_running: bool,
        harness_ok: Option<bool>,
        inline_approval: Option<ApprovalRequest>,
    },
    Translate {
        req_id: u64,
        src_lang: String,
        tgt_lang: String,
        detected_lang: Option<String>,
        output: String,
        provider: String,
        loading: bool,
        ok: bool,
        pending_since_ms: Option<u64>,
    },
    Voice {
        status: String,
        text: String,
        transcript: String,
        rms: [f32; 5],
        steps: Vec<VoiceStepStatus>,
        live: bool,
        expires_at_ms: u64,
    },
    WhisperSetup {
        expires_at_ms: u64,
    },
    UpdateAvailable {
        info: crate::backend::updater::UpdateReleaseInfo,
        expires_at_ms: u64,
    },
    Approval {
        req: ApprovalRequest,
        expires_at_ms: u64,
    },
    Capture {
        path: String,
        renaming: bool,
        flash_start_ms: u64,
        status_msg: String,
        expires_at_ms: u64,
    },
    Reminder {
        message: String,
        at_ms: i64,
        start_ms: u64,
        expires_at_ms: u64,
    },
    AgentCalendarAlert {
        event_id: String,
        title: String,
        time_label: String,
        minutes_before: u32,
        note: String,
        meeting_link: Option<MeetingLink>,
        start_ms: u64,
        expires_at_ms: u64,
    },
    Notif {
        payload: NotifPayload,
        replying: bool,
        expires_at_ms: u64,
    },
    Meeting {
        title: String,
        subtitle: String,
        link: MeetingLink,
        expires_at_ms: u64,
    },
    Done {
        duration_sec: u32,
        expires_at_ms: u64,
    },
    Offline {
        expires_at_ms: u64,
    },
    Welcome {
        started_at_ms: u64,
        expires_at_ms: u64,
    },
}

impl PopupState {
    pub fn is_active(&self) -> bool {
        !matches!(self, PopupState::None)
    }

    pub fn is_expired(&self, now_ms: u64) -> bool {
        match self {
            PopupState::Notif {
                replying: true, ..
            } => false,
            PopupState::Voice { expires_at_ms, .. }
            | PopupState::WhisperSetup { expires_at_ms }
            | PopupState::UpdateAvailable { expires_at_ms, .. }
            | PopupState::Approval { expires_at_ms, .. }
            | PopupState::Capture { expires_at_ms, .. }
            | PopupState::Reminder { expires_at_ms, .. }
            | PopupState::AgentCalendarAlert { expires_at_ms, .. }
            | PopupState::Notif { expires_at_ms, .. }
            | PopupState::Meeting { expires_at_ms, .. }
            | PopupState::Done { expires_at_ms, .. }
            | PopupState::Offline { expires_at_ms, .. }
            | PopupState::Welcome { expires_at_ms, .. } => *expires_at_ms > 0 && now_ms >= *expires_at_ms,
            PopupState::None | PopupState::Ask { .. } | PopupState::Translate { .. } => false,
        }
    }
}

#[derive(Default)]
pub struct PopupUiState {
    pub ask_input: TextInputState,
    pub ask_attachments: Vec<clipboard::PastedAttachment>,
    pub ask_scroll: ScrollState,
    pub translate_input: TextInputState,
    pub translate_out_scroll: ScrollState,
    pub translate_src: String,
    pub translate_tgt: String,
    pub translate_copied_until_ms: u64,
    pub next_translate_id: u64,
    pub voice_scroll: ScrollState,
    pub rename_input: TextInputState,
    pub notif_reply_input: TextInputState,
    pub next_run_id: u64,
    pub math_copied_until_ms: u64,
    pub ask_celebrate_until_ms: u64,
}

#[derive(Debug, Clone, Default)]
pub struct PopupAction {
    pub dismiss: bool,
    pub restart_focus: bool,
    pub focus_ask_on_open: bool,
    pub switch_to_ask: bool,
    pub switch_to_translate: bool,
    pub open_chat: bool,
    pub open_voice_settings: bool,
    pub open_update_settings: bool,
    pub open_files: bool,
    pub open_calendar: bool,
    pub show_toast_clipboard: bool,
    pub ask_ai_image_path: Option<String>,
    pub deleted_screenshot_path: Option<String>,
    pub renamed_screenshot: Option<(String, String)>,
}

pub fn notif_primary_action_label(
    app: &str,
    site: &str,
    title: &str,
    body: &str,
    has_inputs: bool,
) -> &'static str {
    let call_txt = format!("{} {} {}", app, title, body).to_lowercase();
    if [
        "panggilan masuk",
        "incoming call",
        "is calling",
        "menelepon",
        "panggilan suara",
        "panggilan video",
        "voice call",
        "video call",
    ]
    .iter()
    .any(|k| call_txt.contains(k))
    {
        return "Open";
    }
    if has_inputs {
        return "Reply";
    }
    let combined = format!("{} {} {}", app, site, title).to_lowercase();
    if [
        "whatsapp", "zapfast", "discord", "telegram", "instagram", "line", "slack", "messenger",
    ]
    .iter()
    .any(|k| combined.contains(k))
    {
        return "Reply";
    }
    let sys_txt = format!("{} {}", combined, body.to_lowercase());
    if [
        "windows update",
        "security",
        "defender",
        "antivirus",
        "microsoft store",
        "pembaruan",
        "update available",
        "keamanan",
        "restart required",
    ]
    .iter()
    .any(|k| sys_txt.contains(k))
    {
        return "Check";
    }
    "Open"
}

pub fn extract_otp_code(text: &str) -> Option<String> {
    static CTX_RE: OnceLock<Regex> = OnceLock::new();
    static DIG_RE: OnceLock<Regex> = OnceLock::new();
    let low = text.to_lowercase();
    let has_ctx = CTX_RE
        .get_or_init(|| {
            Regex::new(r"\b(otp|kode|code|verif|pin|token|passcode)\b").unwrap()
        })
        .is_match(&low);
    if !has_ctx {
        return None;
    }
    let dig = DIG_RE.get_or_init(|| Regex::new(r"\b(\d{4,8})\b").unwrap());
    dig.captures(text).map(|c| c[1].to_string())
}

pub fn draw_privacy_dots(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id_prefix: &str,
    mut right_x: f32,
    center_y: f32,
    privacy: &PrivacySnapshot,
    input: &UiInput,
) -> f32 {
    if privacy.mic {
        right_x -= 11.0;
        let cx = right_x + 4.5;
        let col = Color::rgb(249, 115, 22);
        d2d.fill_circle(cx, center_y, 6.2, col.with_alpha(0.24));
        d2d.fill_circle(cx, center_y, 3.5, col);
        let tip = if privacy.mic_apps.is_empty() {
            "Microphone is active".to_string()
        } else {
            format!("Microphone active: {}", privacy.mic_apps.join(", "))
        };
        let _ = hits.register(
            format!("{}_mic", id_prefix),
            Rect::new(cx - 6.0, center_y - 6.0, 12.0, 12.0),
            CursorKind::Arrow,
            Some(tip),
            input,
        );
    }
    if privacy.camera {
        right_x -= 11.0;
        let cx = right_x + 4.5;
        let col = Color::rgb(34, 197, 94);
        d2d.fill_circle(cx, center_y, 6.2, col.with_alpha(0.24));
        d2d.fill_circle(cx, center_y, 3.5, col);
        let tip = if privacy.camera_apps.is_empty() {
            "Camera is active".to_string()
        } else {
            format!("Camera active: {}", privacy.camera_apps.join(", "))
        };
        let _ = hits.register(
            format!("{}_cam", id_prefix),
            Rect::new(cx - 6.0, center_y - 6.0, 12.0, 12.0),
            CursorKind::Arrow,
            Some(tip),
            input,
        );
    }
    right_x
}

fn is_voice_listening(status: &str) -> bool {
    status.eq_ignore_ascii_case("listening") || status.eq_ignore_ascii_case("Mendengarkan")
}

fn is_voice_done(status: &str) -> bool {
    status.eq_ignore_ascii_case("done") || status.eq_ignore_ascii_case("Selesai")
}

fn is_voice_error(status: &str) -> bool {
    status.eq_ignore_ascii_case("error") || status.eq_ignore_ascii_case("Gagal")
}

fn notif_effective_body<'a>(payload: &'a NotifPayload, buf: &'a mut String) -> &'a str {
    if payload.is_call && payload.body.trim().is_empty() {
        *buf = format!("Incoming call • {}", payload.app);
        buf.as_str()
    } else {
        payload.body.as_str()
    }
}

pub fn notif_popup_height(body_measured_h: f32, replying: bool) -> f32 {
    let bh = if body_measured_h <= 0.5 {
        0.0
    } else {
        body_measured_h.clamp(15.5, 78.0)
    };
    let text_bottom = if bh > 0.0 { 23.0 + bh } else { 21.0 };
    let content_h = text_bottom.max(38.0);
    let btn_h = if replying { 28.0 } else { 24.0 };
    let max_h = if replying { 166.0 } else { 162.0 };
    (28.0 + content_h + 8.0 + btn_h).ceil().clamp(98.0, max_h)
}

pub fn popup_target_size(
    popup: &PopupState,
    state: &PopupUiState,
    has_ask_continue: bool,
    d2d: &mut D2dEngine,
) -> (f32, f32) {
    match popup {
        PopupState::None => (240.0, 30.0),
        PopupState::Ask {
            answer,
            loading,
            proposal,
            harness_cmd,
            inline_approval,
            ..
        } => {
            let ask_w = 508.0;
            let live_math = ask::eval_inline_math(&state.ask_input.text);
            let live_spot = if live_math.is_none() && !*loading && answer.is_empty() {
                ask::match_spotlight_app(&state.ask_input.text)
            } else {
                None
            };
            let right_pill_w = if live_math.is_some() {
                68.0
            } else if let Some(ref sp) = live_spot {
                let lbl = format!("↵ Open {}", sp.label);
                let pill_st = TextStyle::default().size(10.5).semibold().nowrap();
                (d2d.measure_text(&lbl, 160.0, &pill_st).0 + 22.0).clamp(76.0, 168.0)
            } else {
                0.0
            };
            let show_translate_btn = state.ask_input.text.is_empty()
                && state.ask_attachments.is_empty()
                && !*loading
                && inline_approval.is_none();
            let right_action_w = if show_translate_btn { 80.0 } else { 48.0 };
            let input_w = (ask_w - 52.0 - right_action_w - right_pill_w).max(120.0);
            let inp_st = TextStyle::default()
                .size(14.0)
                .color(Color::white(0.95))
                .line_height(19.0);
            let inp_h = if !state.ask_input.text.is_empty() {
                state
                    .ask_input
                    .measure_composer_height(d2d, input_w, 0.0, 4.0, &inp_st, 34.0, 114.0)
            } else {
                34.0
            };
            let top_bar_h = (inp_h + 18.0).max(52.0);
            let att_h = if !state.ask_attachments.is_empty() { 30.0 } else { 0.0 };

            if inline_approval.is_some() {
                return (ask_w, (top_bar_h + att_h + 136.0).min(360.0));
            }
            let harness_h = if !harness_cmd.is_empty() { 34.0 } else { 0.0 };
            if answer.is_empty() && harness_cmd.is_empty() && state.ask_attachments.is_empty() {
                if *loading {
                    return (ask_w, top_bar_h.max(54.0));
                }
                return (ask_w, top_bar_h);
            }
            if *loading && answer.is_empty() {
                return (ask_w, (top_bar_h + att_h + harness_h + 12.0).min(360.0));
            }
            let body_w = ask_w - 36.0;
            let st = TextStyle::default().size(12.2).line_height(17.5);
            let (_, th) = if answer.is_empty() {
                (0.0, 0.0)
            } else {
                d2d.measure_text(answer, body_w - 8.0, &st)
            };
            let prop_h = if proposal.is_some() { 30.0 } else { 0.0 };
            let cont_h = if has_ask_continue
                && !*loading
                && inline_approval.is_none()
                && (!answer.is_empty() || !harness_cmd.is_empty())
            {
                30.0
            } else {
                0.0
            };
            let ans_pad = if answer.is_empty() { 10.0 } else { 24.0 };
            let total_h = top_bar_h + att_h + harness_h + th.min(184.0) + prop_h + cont_h + ans_pad;
            (ask_w, total_h.clamp(top_bar_h, 404.0))
        }
        PopupState::Translate { .. } => (560.0, 264.0),
        PopupState::Voice {
            status,
            text,
            transcript,
            steps,
            live,
            ..
        } => {
            if is_voice_listening(status) {
                if *live {
                    (364.0, 68.0)
                } else {
                    (340.0, 68.0)
                }
            } else {
                let done = is_voice_done(status);
                let err = is_voice_error(status);
                let speaking = status.eq_ignore_ascii_case("speaking")
                    || status.eq_ignore_ascii_case("Berbicara");
                let has_quote = !transcript.trim().is_empty();
                let last_step = steps
                    .iter()
                    .rfind(|s| !s.label.trim().is_empty());
                let has_cmd = last_step.is_some();
                let cmd_running = last_step
                    .map(|s| matches!(s.state, StepProgress::Active))
                    .unwrap_or(false);
                let quote_h = if has_quote { 19.0 } else { 0.0 };
                let cmd_h = if has_cmd { 28.0 } else { 0.0 };

                if done || err || (speaking && !text.trim().is_empty()) {
                    let st = TextStyle::default().size(12.5).semibold().line_height(17.0);
                    let (_, th) = d2d.measure_text(text, 326.0, &st);
                    let h = (32.0 + quote_h + cmd_h + th.min(114.0)).clamp(76.0, 194.0);
                    (456.0, h)
                } else {
                    let think_h = if cmd_running { 0.0 } else { 26.0 };
                    let h = (26.0 + quote_h + cmd_h + think_h).clamp(70.0, 114.0);
                    (456.0, h)
                }
            }
        }
        PopupState::WhisperSetup { .. } => (420.0, 96.0),
        PopupState::UpdateAvailable { .. } => (420.0, 96.0),
        PopupState::Approval { req, .. } => {
            if !req.options.is_empty() {
                let opt_cnt = req.options.len().min(6) as f32;
                let has_desc = req.options.iter().take(6).any(|o| !o.description.is_empty());
                let row_h = if has_desc { 42.0 } else { 32.0 };
                let has_hint = req.mirror_status != crate::events::MirrorCardStatus::None
                    || req.multi_select
                    || req.question_count > 1;
                let hint_h = if has_hint { 26.0 } else { 0.0 };
                let title_h = d2d
                    .measure_text(
                        &req.title,
                        372.0,
                        &TextStyle::default().size(12.5).semibold().line_height(16.5),
                    )
                    .1
                    .clamp(18.0, 38.0);
                let h = (66.0 + title_h + hint_h + opt_cnt * (row_h + 6.0)).clamp(154.0, 372.0);
                (468.0, h)
            } else {
                let det_st = TextStyle::default().size(11.0).line_height(15.0);
                let dh = if req.detail.trim().is_empty() {
                    0.0
                } else {
                    d2d.measure_text(&req.detail, 256.0, &det_st).1.min(46.0)
                };
                let h = (62.0 + dh).clamp(94.0, 142.0);
                (420.0, h)
            }
        }
        PopupState::Capture { .. } => (530.0, 150.0),
        PopupState::Reminder { .. } => (402.0, 132.0),
        PopupState::AgentCalendarAlert { .. } => (428.0, 122.0),
        PopupState::Notif {
            payload, replying, ..
        } => {
            let w: f32 = if *replying { 418.0 } else { 412.0 };
            let tw = (w - 28.0 - 50.0).max(140.0);
            let mut body_buf = String::new();
            let body_s = notif_effective_body(payload, &mut body_buf);
            let body_h = if body_s.trim().is_empty() {
                0.0
            } else {
                d2d.measure_text(
                    body_s,
                    tw,
                    &TextStyle::default().size(11.0).line_height(15.5),
                )
                .1
            };
            (w, notif_popup_height(body_h, *replying))
        }
        PopupState::Meeting { .. } => (396.0, 62.0),
        PopupState::Done { .. } => (340.0, 124.0),
        PopupState::Offline { .. } => (376.0, 66.0),
        PopupState::Welcome { .. } => (356.0, 68.0),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_popup(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    popup: &mut PopupState,
    state: &mut PopupUiState,
    settings: &Settings,
    custom_photo: &str,
    accent: Color,
    privacy: &PrivacySnapshot,
    active_interrupted: Option<&InterruptedCheckpoint>,
    comp_renderer: &mut CompanionRenderer,
    comp_state: &mut CompanionState,
    svc: &BackendServices,
    input: &UiInput,
) -> PopupAction {
    let mut act = PopupAction::default();
    let esc_pressed = input
        .keys
        .iter()
        .any(|k| k.vk == crate::ui::widgets::VK_ESCAPE);
    let area = notch_rect.inset(14.0, 14.0);
    if (privacy.mic || privacy.camera)
        && !matches!(
            popup,
            PopupState::Meeting { .. }
                | PopupState::AgentCalendarAlert { .. }
                | PopupState::Ask { .. }
                | PopupState::Translate { .. }
                | PopupState::Welcome { .. }
        )
    {
        let priv_rx = if settings.is_island() {
            notch_rect.right() - 24.0
        } else {
            notch_rect.right() - 12.0
        };
        let _ = draw_privacy_dots(
            d2d,
            hits,
            "pop_priv",
            priv_rx,
            notch_rect.y + 12.0,
            privacy,
            input,
        );
    }

    match popup {
        PopupState::None => {}
        PopupState::Ask {
            run_id,
            query,
            loading,
            ok,
            answer,
            proposal,
            proposal_saved,
            harness_cmd,
            harness_running,
            harness_ok,
            inline_approval,
        } => {
            state.ask_input.multiline = true;
            state.ask_input.rich_paste = true;

            // Live iPhone-style inline math ('=') & macOS Spotlight instant app launcher
            let live_math = ask::eval_inline_math(&state.ask_input.text);
            let copied_badge_active = input.now_ms < state.math_copied_until_ms;
            let live_spotlight = if live_math.is_none()
                && !copied_badge_active
                && !*loading
                && answer.is_empty()
                && state.ask_attachments.is_empty()
            {
                ask::match_spotlight_app(&state.ask_input.text)
            } else {
                None
            };

            let spotlight_pill_info: Option<(String, f32)> = live_spotlight.as_ref().map(|sp| {
                let lbl = format!("↵ Open {}", sp.label);
                let pill_st = TextStyle::default().size(10.5).semibold().nowrap();
                let pw = (d2d.measure_text(&lbl, 160.0, &pill_st).0 + 20.0).clamp(76.0, 166.0);
                (lbl, pw)
            });

            let input_x = notch_rect.x + 52.0;
            let show_translate_btn = state.ask_input.text.is_empty()
                && state.ask_attachments.is_empty()
                && !*loading
                && inline_approval.is_none();
            let right_action_w = if show_translate_btn { 80.0 } else { 48.0 };
            let right_pill_w = if live_math.is_some() || copied_badge_active {
                68.0
            } else if let Some((_, pw)) = &spotlight_pill_info {
                *pw + 6.0
            } else if settings.dive_mode {
                54.0
            } else {
                0.0
            };
            let input_w = (notch_rect.right() - input_x - right_action_w - right_pill_w).max(120.0);
            let ask_txt_st = TextStyle::default()
                .size(14.0)
                .color(Color::white(0.95))
                .line_height(19.0);
            // Measure height for BOTH explicit newlines AND automatic soft-wrapping so text never clips!
            let inp_h = if !state.ask_input.text.is_empty() {
                state
                    .ask_input
                    .measure_composer_height(d2d, input_w, 0.0, 4.0, &ask_txt_st, 34.0, 114.0)
            } else {
                34.0
            };
            let top_bar_h = (inp_h + 18.0).max(52.0);
            let top_cy = notch_rect.y + top_bar_h * 0.5;
            let anchor_cy = notch_rect.y + 26.0;

            // Left: SelaBar Companion Mascot (no divider line between mascot & input) — click to cycle
            let comp_r = Rect::new(notch_rect.x + 14.0, anchor_cy - 15.0, 30.0, 30.0);
            let is_celebrating =
                !*loading && !*harness_running && input.now_ms < state.ask_celebrate_until_ms;
            comp_state.mood = if *loading || *harness_running {
                CompanionMood::Think
            } else if is_celebrating {
                CompanionMood::Hop
            } else {
                CompanionMood::Idle
            };
            if is_celebrating {
                comp_state.laugh_until_ms = comp_state
                    .laugh_until_ms
                    .max(state.ask_celebrate_until_ms);
            }
            let ask_comp_clicked = comp_renderer.draw(
                d2d,
                hits,
                "ask_comp",
                comp_r,
                27.0,
                &settings.avatar,
                settings.accent_hex(),
                custom_photo,
                comp_state,
                input,
            );
            CompanionRenderer::cycle_avatar_on_click(
                ask_comp_clicked,
                settings,
                custom_photo,
                &svc.store,
                &svc.ui,
            );

            let inp_r = Rect::new(input_x, top_cy - inp_h * 0.5, input_w, inp_h);
            let mut ask_box_style = TextInputStyle::borderless();
            ask_box_style.pad_left = 0.0;
            ask_box_style.pad_right = 4.0;

            let placeholder_txt = if *loading && state.ask_input.text.is_empty() && !query.is_empty() {
                query.as_str()
            } else if settings.dive_mode {
                crate::state::tr(
                    settings.is_id(),
                    "Dive — type direct action...",
                    "Dive — ketik perintah langsung...",
                )
            } else {
                crate::state::tr(settings.is_id(), "Ask SelaBar anything", "Tanya SelaBar apa saja")
            };
            let ia = state.ask_input.draw_styled(
                d2d,
                hits,
                "popup_ask_inp",
                inp_r,
                placeholder_txt,
                false,
                Some(ask_txt_st.clone()),
                &ask_box_style,
                input,
            );
            if !ia.pasted_attachments.is_empty() {
                append_unique_attachments(&mut state.ask_attachments, ia.pasted_attachments, 6);
            }

            let mut fire_query: Option<String> = None;
            let mut accept_math = false;
            let mut launch_spotlight = false;
            let tab_hit = input.keys.iter().any(|k| k.vk == 0x09 && !k.ctrl && !k.alt);
            let ctrl_enter = input
                .keys
                .iter()
                .any(|k| k.vk == crate::ui::widgets::VK_RETURN && k.ctrl);

            // Render live inline math result right after '=' (e.g. `21 x 70 = 1.470`)
            if let Some(ref m) = live_math {
                if !state.ask_input.text.contains('\n') {
                    let trimmed_end = state.ask_input.text.trim_end();
                    let (typed_w, _) = d2d.measure_text(trimmed_end, inp_r.w, &ask_txt_st);
                    let ghost_x = (inp_r.x + typed_w + 7.0).min(inp_r.right() - 10.0);
                    let ghost_max_w =
                        (notch_rect.right() - right_action_w - right_pill_w - ghost_x + 4.0)
                            .max(0.0);
                    if ghost_max_w >= 26.0 {
                        let math_st = TextStyle::default()
                            .size(14.5)
                            .semibold()
                            .color(Color::rgb(56, 189, 248))
                            .vcenter()
                            .nowrap()
                            .ellipsis();
                        let (mw, _) = d2d.measure_text(&m.display, ghost_max_w, &math_st);
                        let res_r =
                            Rect::new(ghost_x, inp_r.y, mw.min(ghost_max_w) + 6.0, inp_r.h);
                        let rh = hits.register(
                            "ask_math_inline",
                            res_r,
                            CursorKind::Pointer,
                            Some(format!("Result: {} — click or press Enter to copy", m.display)),
                            input,
                        );
                        d2d.draw_text(&m.display, res_r, &math_st);
                        if rh.clicked {
                            accept_math = true;
                        }
                    }
                }

                // Right subtle copy pill `↵ Salin`
                let pill_r = Rect::new(
                    notch_rect.right() - right_action_w - 64.0,
                    anchor_cy - 11.5,
                    60.0,
                    23.0,
                );
                let ph = hits.register(
                    "ask_math_copy",
                    pill_r,
                    CursorKind::Pointer,
                    Some(format!("Copy {} to clipboard", m.raw)),
                    input,
                );
                d2d.fill_rounded_rect(
                    pill_r,
                    11.5,
                    Color::rgba(56, 189, 248, if ph.hovered { 0.28 } else { 0.16 }),
                );
                d2d.stroke_rounded_rect(
                    pill_r,
                    11.5,
                    1.0,
                    Color::rgba(56, 189, 248, if ph.hovered { 0.65 } else { 0.36 }),
                );
                d2d.draw_text(
                    "↵ Copy",
                    pill_r,
                    &TextStyle::default()
                        .size(10.5)
                        .semibold()
                        .color(Color::rgb(186, 230, 253))
                        .center()
                        .vcenter(),
                );
                if ph.clicked || tab_hit {
                    accept_math = true;
                }
            } else if copied_badge_active {
                let pill_r = Rect::new(
                    notch_rect.right() - right_action_w - 64.0,
                    anchor_cy - 11.5,
                    60.0,
                    23.0,
                );
                d2d.fill_rounded_rect(pill_r, 11.5, Color::rgba(52, 211, 153, 0.18));
                d2d.draw_text(
                    "✓ Copied",
                    pill_r,
                    &TextStyle::default()
                        .size(10.5)
                        .semibold()
                        .color(Color::rgb(52, 211, 153))
                        .center()
                        .vcenter(),
                );
            } else if let (Some(ref sp), Some((ref lbl, pw))) =
                (&live_spotlight, &spotlight_pill_info)
            {
                // macOS Spotlight instant app badge (Enter to open locally without AI; Ctrl+Enter to ask AI)
                let pill_r = Rect::new(
                    notch_rect.right() - right_action_w - *pw - 4.0,
                    anchor_cy - 11.5,
                    *pw,
                    23.0,
                );
                let sh_sp = hits.register(
                    "ask_spotlight_open",
                    pill_r,
                    CursorKind::Pointer,
                    Some(format!(
                        "Open {} directly without AI (Enter) · Ctrl+Enter ask AI",
                        sp.label
                    )),
                    input,
                );
                d2d.fill_rounded_rect(
                    pill_r,
                    11.5,
                    Color::rgba(52, 211, 153, if sh_sp.hovered { 0.28 } else { 0.16 }),
                );
                d2d.stroke_rounded_rect(
                    pill_r,
                    11.5,
                    1.0,
                    Color::rgba(52, 211, 153, if sh_sp.hovered { 0.65 } else { 0.36 }),
                );
                d2d.draw_text(
                    lbl,
                    pill_r,
                    &TextStyle::default()
                        .size(10.5)
                        .semibold()
                        .color(Color::rgb(167, 243, 208))
                        .center()
                        .vcenter()
                        .nowrap()
                        .ellipsis(),
                );
                if sh_sp.clicked {
                    launch_spotlight = true;
                }
            } else if settings.dive_mode {
                let pill_r = Rect::new(
                    notch_rect.right() - right_action_w - 50.0,
                    anchor_cy - 10.5,
                    46.0,
                    21.0,
                );
                let dh = hits.register(
                    "ask_dive_badge",
                    pill_r,
                    CursorKind::Pointer,
                    Some(
                        crate::state::tr(
                            settings.is_id(),
                            "Dive mode active — click to turn off",
                            "Mode Dive aktif — klik untuk mematikan",
                        )
                        .to_string(),
                    ),
                    input,
                );
                d2d.fill_rounded_rect(
                    pill_r,
                    10.5,
                    Color::rgba(56, 189, 248, if dh.hovered { 0.28 } else { 0.16 }),
                );
                d2d.stroke_rounded_rect(
                    pill_r,
                    10.5,
                    1.0,
                    Color::rgba(56, 189, 248, if dh.hovered { 0.70 } else { 0.45 }),
                );
                d2d.draw_text(
                    "DIVE",
                    pill_r,
                    &TextStyle::default()
                        .size(9.5)
                        .bold()
                        .color(Color::rgb(125, 211, 252))
                        .center()
                        .vcenter(),
                );
                if dh.clicked {
                    let mut m = serde_json::Map::new();
                    m.insert("diveMode".to_string(), serde_json::Value::Bool(false));
                    svc.store.patch_settings(Some(&svc.ui), m);
                }
            }

            if ia.escaped || esc_pressed {
                if let Some(req) = inline_approval.take() {
                    if !svc.approval.respond(&req.id, "deny") {
                        svc.pipe.respond(&req.id, "deny");
                    }
                    svc.ask_ctrl.set_pending_approval(None);
                } else {
                    svc.ask_ctrl.cancel_active(&svc.approval, &svc.pipe);
                    state.next_run_id += 1;
                    state.ask_attachments.clear();
                    hits.focused_input = None;
                    act.dismiss = true;
                }
                return act;
            }

            let can_submit =
                !state.ask_input.text.trim().is_empty() || !state.ask_attachments.is_empty();
            if ia.submitted && inline_approval.is_none() {
                if live_math.is_some() {
                    accept_math = true;
                } else if live_spotlight.is_some() && !ctrl_enter {
                    launch_spotlight = true;
                } else if can_submit {
                    fire_query = Some(state.ask_input.text.trim().to_string());
                }
            }

            if accept_math {
                if let Some(m) = live_math {
                    clipboard::copy_text(&m.raw);
                    let completed = format!("{} = {}", m.expr, m.display);
                    state.ask_input.set_text(completed);
                    state.ask_input.focused = true;
                    hits.focused_input = Some("input:popup_ask_inp".to_string());
                    state.math_copied_until_ms = input.now_ms + 1600;
                    fire_query = None;
                }
            }

            // Right action icon(s): optional Translate shortcut (hidden once user types) + Search/Stop
            let act_r = Rect::new(notch_rect.right() - 40.0, anchor_cy - 14.0, 28.0, 28.0);
            if show_translate_btn {
                let tr_r = Rect::new(act_r.x - 32.0, anchor_cy - 14.0, 28.0, 28.0);
                let th = hits.register(
                    "ask_translate_btn",
                    tr_r,
                    CursorKind::Pointer,
                    Some(
                        crate::state::tr(settings.is_id(), "Translate", "Terjemahkan")
                            .to_string(),
                    ),
                    input,
                );
                d2d.fill_circle(
                    tr_r.center_x(),
                    tr_r.center_y(),
                    14.0,
                    Color::white(if th.hovered { 0.14 } else { 0.07 }),
                );
                d2d.draw_icon(
                    IconId::Languages,
                    Rect::new(tr_r.center_x() - 7.5, tr_r.center_y() - 7.5, 15.0, 15.0),
                    Color::white(if th.hovered { 0.96 } else { 0.78 }),
                    1.9,
                    1.0,
                );
                if th.clicked {
                    act.switch_to_translate = true;
                    return act;
                }
            }
            let sh = hits.register(
                "ask_send_btn",
                act_r,
                CursorKind::Pointer,
                Some(
                    (if *loading {
                        "Stop"
                    } else if live_spotlight.is_some() {
                        "Open app (Enter)"
                    } else {
                        "Ask SelaBar (Enter)"
                    })
                    .to_string(),
                ),
                input,
            );
            if *loading {
                if sh.hovered {
                    d2d.fill_circle(act_r.center_x(), act_r.center_y(), 13.0, Color::white(0.14));
                    d2d.fill_rounded_rect(
                        Rect::new(act_r.center_x() - 4.0, act_r.center_y() - 4.0, 8.0, 8.0),
                        1.5,
                        Color::white(0.92),
                    );
                } else {
                    d2d.draw_spinning_box(
                        act_r.center_x(),
                        act_r.center_y(),
                        15.0,
                        input.now_ms,
                        Color::rgb(56, 189, 248),
                    );
                }
            } else {
                if sh.hovered {
                    d2d.fill_circle(act_r.center_x(), act_r.center_y(), 13.5, Color::white(0.10));
                }
                d2d.draw_icon(
                    IconId::Search,
                    Rect::new(act_r.center_x() - 8.5, act_r.center_y() - 8.5, 17.0, 17.0),
                    Color::white(if can_submit || sh.hovered { 0.96 } else { 0.62 }),
                    2.0,
                    1.0,
                );
            }
            if sh.clicked {
                if *loading {
                    svc.ask_ctrl.cancel_active(&svc.approval, &svc.pipe);
                    state.next_run_id += 1;
                    *run_id = state.next_run_id;
                    *loading = false;
                    *ok = true;
                    *harness_running = false;
                    if !harness_cmd.is_empty() && harness_ok.is_none() {
                        *harness_ok = Some(false);
                    }
                    *inline_approval = None;
                    if answer.trim().is_empty() {
                        *answer = "Stopped mid-task. Step context saved — type 'continue' or click Resume.".to_string();
                    }
                    fire_query = None;
                } else if can_submit {
                    if let Some(m) = ask::eval_inline_math(&state.ask_input.text) {
                        clipboard::copy_text(&m.raw);
                        state.ask_input.set_text(format!("{} = {}", m.expr, m.display));
                        state.ask_input.focused = true;
                        hits.focused_input = Some("input:popup_ask_inp".to_string());
                        state.math_copied_until_ms = input.now_ms + 1600;
                    } else if live_spotlight.is_some() {
                        launch_spotlight = true;
                    } else {
                        fire_query = Some(state.ask_input.text.trim().to_string());
                    }
                }
            }

            if launch_spotlight {
                if let Some(sp) = live_spotlight {
                    let key = sp.key;
                    let app_id = sp.app_id;
                    let label = sp.label;
                    svc.rt.spawn_blocking(move || {
                        let _ = system::launch_spotlight_target(&key, app_id.as_deref(), &label);
                    });
                    state.ask_input.clear();
                    state.ask_attachments.clear();
                    hits.focused_input = None;
                    act.dismiss = true;
                    return act;
                }
            }

            // Expandable body below the sleek Ask pill row (attachments, tool pill, answer, proposal, or approval)
            let has_lower = !state.ask_attachments.is_empty()
                || inline_approval.is_some()
                || !harness_cmd.is_empty()
                || !answer.is_empty();
            if has_lower && notch_rect.h > top_bar_h + 12.0 {
                let body_x = notch_rect.x + 18.0;
                let body_w = (notch_rect.w - 36.0).max(160.0);
                let mut cur_y = notch_rect.y + top_bar_h;
                d2d.draw_line(
                    body_x,
                    cur_y,
                    body_x + body_w,
                    cur_y,
                    1.0,
                    Color::white(0.08),
                );
                cur_y += 8.0;

                if !state.ask_attachments.is_empty() {
                    let chip_strip = Rect::new(body_x, cur_y, body_w, 22.0);
                    draw_attachment_chips(
                        d2d,
                        hits,
                        "ask_att",
                        chip_strip,
                        &mut state.ask_attachments,
                        input,
                    );
                    cur_y += 28.0;
                }

                if let Some(req) = inline_approval.clone() {
                    let card = Rect::new(
                        body_x,
                        cur_y,
                        body_w,
                        (notch_rect.bottom() - 12.0 - cur_y).max(96.0),
                    );
                    d2d.fill_rounded_rect(card, 12.0, Color::rgb(20, 20, 24));
                    d2d.stroke_rounded_rect(card, 12.0, 1.0, Color::white(0.11));

                    let hdr_icon = if req.tool == "calendar_add" {
                        IconId::Calendar
                    } else {
                        IconId::Terminal
                    };
                    d2d.draw_icon(
                        hdr_icon,
                        Rect::new(card.x + 11.0, card.y + 10.0, 14.0, 14.0),
                        Color::rgb(251, 191, 36),
                        2.0,
                        1.0,
                    );
                    let title_txt = if req.title.is_empty() {
                        crate::state::tr(settings.is_id(), "Permission required", "Perlu izin")
                    } else {
                        req.title.as_str()
                    };
                    d2d.draw_text(
                        title_txt,
                        Rect::new(card.x + 30.0, card.y + 8.0, card.w - 42.0, 18.0),
                        &TextStyle::default()
                            .size(12.0)
                            .semibold()
                            .color(Color::white(0.95))
                            .vcenter()
                            .ellipsis(),
                    );

                    let cmd_box = Rect::new(
                        card.x + 10.0,
                        card.y + 30.0,
                        card.w - 20.0,
                        (card.h - 68.0).max(26.0),
                    );
                    d2d.fill_rounded_rect(cmd_box, 8.0, Color::rgb(10, 10, 12));
                    d2d.stroke_rounded_rect(cmd_box, 8.0, 1.0, Color::white(0.08));
                    let shown_det = if req.tool == "calendar_add" {
                        req.detail.clone()
                    } else {
                        format!("$ {}", req.detail)
                    };
                    d2d.draw_text(
                        &shown_det,
                        cmd_box.inset(8.0, 4.0),
                        &TextStyle::default()
                            .size(11.0)
                            .mono()
                            .color(Color::white(0.86))
                            .vcenter()
                            .ellipsis(),
                    );

                    let btn_y = card.bottom() - 30.0;
                    let allow_lbl = if req.tool == "calendar_add" {
                        crate::state::tr(settings.is_id(), "Save  ↵", "Save  ↵")
                    } else {
                        "Run  ↵"
                    };
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "appr_ask_deny",
                        Rect::new(card.right() - 178.0, btn_y, 82.0, 23.0),
                        crate::state::tr(settings.is_id(), "Deny  esc", "Tolak  esc"),
                        false,
                        None,
                        input,
                    ) {
                        if !svc.approval.respond(&req.id, "deny") {
                            svc.pipe.respond(&req.id, "deny");
                        }
                        svc.ask_ctrl.set_pending_approval(None);
                        *inline_approval = None;
                    }
                    let allow_clicked = draw_pill_btn(
                        d2d,
                        hits,
                        "appr_ask_allow",
                        Rect::new(card.right() - 88.0, btn_y, 78.0, 23.0),
                        allow_lbl,
                        true,
                        Some(Color::rgb(52, 211, 153)),
                        input,
                    );
                    let enter_hit = input
                        .keys
                        .iter()
                        .any(|k| k.vk == crate::ui::widgets::VK_RETURN && !k.ctrl && !k.alt);
                    if allow_clicked || (enter_hit && state.ask_input.text.is_empty()) {
                        if !svc.approval.respond(&req.id, "allow") {
                            svc.pipe.respond(&req.id, "allow");
                        }
                        svc.ask_ctrl.set_pending_approval(None);
                        *inline_approval = None;
                    }
                } else {
                    if !harness_cmd.is_empty() {
                        let pill = Rect::new(body_x, cur_y, body_w, 24.0);
                        d2d.fill_rounded_rect(pill, 8.0, Color::rgb(20, 20, 24));
                        d2d.stroke_rounded_rect(pill, 8.0, 1.0, Color::white(0.09));
                        let status_w = if *harness_running { 26.0 } else { 64.0 };
                        d2d.draw_text(
                            &format!("$ {}", harness_cmd),
                            Rect::new(pill.x + 9.0, pill.y, pill.w - status_w - 14.0, pill.h),
                            &TextStyle::default()
                                .size(10.5)
                                .mono()
                                .color(Color::white(0.84))
                                .vcenter()
                                .ellipsis(),
                        );
                        if *harness_running {
                            d2d.draw_spinning_box(
                                pill.right() - 15.0,
                                pill.center_y(),
                                9.0,
                                input.now_ms,
                                Color::rgb(251, 191, 36),
                            );
                        } else {
                            let (st_txt, st_col) = if *harness_ok == Some(false) {
                                ("× Failed", Color::rgb(248, 113, 113))
                            } else {
                                ("✓ Done", Color::rgb(52, 211, 153))
                            };
                            d2d.draw_text(
                                st_txt,
                                Rect::new(pill.right() - status_w - 6.0, pill.y, status_w, pill.h),
                                &TextStyle::default()
                                    .size(10.5)
                                    .semibold()
                                    .color(st_col)
                                    .right()
                                    .vcenter(),
                            );
                        }
                        cur_y += 30.0;
                    }

                    let show_continue = !*loading
                        && inline_approval.is_none()
                        && active_interrupted.is_some()
                        && (!answer.is_empty() || !harness_cmd.is_empty());
                    let cont_h = if show_continue { 30.0 } else { 0.0 };

                    if !answer.is_empty() {
                        let prop_h = if proposal.is_some() { 30.0 } else { 0.0 };
                        let ans_h = (notch_rect.bottom() - 12.0 - cur_y - prop_h - cont_h).max(22.0);
                        let ans_r = Rect::new(body_x, cur_y, body_w, ans_h);
                        let st = TextStyle::default()
                            .size(12.2)
                            .color(if *ok {
                                Color::white(0.92)
                            } else {
                                Color::rgb(255, 110, 90)
                            })
                            .line_height(17.5);
                        let (_, ch) = d2d.measure_text(answer, ans_r.w - 6.0, &st);
                        state.ask_scroll.update_bounds(ans_r.h, ch + 4.0, input);
                        state.ask_scroll.handle_wheel(ans_r, false, input);
                        d2d.push_clip_rect(ans_r);
                        d2d.draw_text(
                            answer,
                            Rect::new(
                                ans_r.x,
                                ans_r.y - state.ask_scroll.offset,
                                ans_r.w - 6.0,
                                ch + 4.0,
                            ),
                            &st,
                        );
                        d2d.pop_clip_rect();
                        state.ask_scroll.draw_v_bar(d2d, ans_r, input);
                    }

                    if let Some(p) = proposal.as_ref() {
                        let py = notch_rect.bottom() - 12.0 - 22.0 - cont_h;
                        d2d.draw_text(
                            &format!("{} ({})", p.title, p.at_iso.replace('T', " ")),
                            Rect::new(body_x, py, body_w - 166.0, 22.0),
                            &TextStyle::default()
                                .size(10.5)
                                .color(Color::rgb(147, 197, 253))
                                .vcenter()
                                .ellipsis(),
                        );
                        if draw_pill_btn(
                            d2d,
                            hits,
                            "ask_add_cal",
                            Rect::new(body_x + body_w - 158.0, py, 158.0, 22.0),
                            if *proposal_saved {
                                "✓ Saved to Calendar"
                            } else {
                                "+ Add to Calendar"
                            },
                            *proposal_saved,
                            Some(Color::rgb(56, 189, 248)),
                            input,
                        ) && !*proposal_saved
                        {
                            let saved_ev = ask::accept_proposal_to_calendar(&svc.store, &svc.ui, p);
                            let st_c = svc.store.clone();
                            let ui_c = svc.ui.clone();
                            svc.rt.spawn(async move {
                                crate::backend::gcal::push_create_event(st_c, ui_c, saved_ev).await;
                            });
                            *proposal_saved = true;
                        }
                    }

                    if show_continue {
                        if let Some(cp) = active_interrupted {
                            let cy = notch_rect.bottom() - 12.0 - 24.0;
                            let hint = if cp.steps.is_empty() {
                                "Previous step context saved".to_string()
                            } else {
                                format!("{} steps saved — ready to resume", cp.steps.len())
                            };
                            d2d.draw_text(
                                &hint,
                                Rect::new(body_x, cy, (body_w - 110.0).max(60.0), 24.0),
                                &TextStyle::default()
                                    .size(10.5)
                                    .color(Color::white(0.56))
                                    .vcenter()
                                    .ellipsis(),
                            );
                            if draw_pill_btn(
                                d2d,
                                hits,
                                "ask_continue_btn",
                                Rect::new(body_x + body_w - 100.0, cy, 100.0, 24.0),
                                "↻ Resume",
                                true,
                                Some(Color::rgb(56, 189, 248)),
                                input,
                            ) {
                                fire_query = Some("lanjutin".to_string());
                            }
                        }
                    }
                }
            }

            if let Some(q) = fire_query {
                let atts = std::mem::take(&mut state.ask_attachments);
                let display_q = if atts.is_empty() {
                    q.clone()
                } else {
                    let sum = executor::format_attachment_summary(&atts);
                    if q.is_empty() {
                        sum
                    } else {
                        format!("{} {}", sum, q)
                    }
                };
                state.ask_input.clear();
                state.ask_scroll.offset = 0.0;
                state.next_run_id += 1;
                let rid = state.next_run_id;
                *run_id = rid;
                *query = display_q;
                *loading = true;
                *ok = true;
                answer.clear();
                *proposal = None;
                *proposal_saved = false;
                harness_cmd.clear();
                *harness_running = false;
                *harness_ok = None;
                *inline_approval = None;
                let cancel = svc.ask_ctrl.start_run(rid, &svc.approval, &svc.pipe);
                if settings.dive_mode {
                    // Dive mode (DeskDive / Skydive / Freefall): immediately hide the Ask panel
                    // so the screen is unobstructed and all status/output renders right beside the real cursor.
                    svc.guide_overlay.ensure_window_started(svc.ui.clone());
                    svc.voice.hotkeys.set_escape_captured(true);
                    let short_q: String = q.chars().take(36).collect();
                    svc.guide_overlay.set_pointer_thinking_here(if short_q.is_empty() {
                        "Dive...".to_string()
                    } else {
                        format!("Dive: {}", short_q)
                    });
                    act.dismiss = true;
                }
                let svc_c = svc.clone();
                let jh = svc.rt.spawn(async move {
                    ask::run_ask_query_with_attachments(svc_c, rid, q, atts, Some(cancel)).await;
                });
                svc.ask_ctrl.attach_abort(rid, jh.abort_handle());
            }
        }

        PopupState::Translate {
            req_id,
            src_lang,
            tgt_lang,
            detected_lang,
            output,
            provider,
            loading,
            ok,
            pending_since_ms,
        } => {
            state.translate_input.multiline = true;
            state.translate_input.top_align = true;
            state.translate_input.rich_paste = false;
            state.translate_input.max_chars = Some(800);

            // Header row: Mascot + "Translate" | right active blue 文A toggle + Close
            let hdr_cy = notch_rect.y + 27.0;
            let comp_r = Rect::new(notch_rect.x + 16.0, hdr_cy - 14.0, 28.0, 28.0);
            comp_state.mood = if *loading {
                CompanionMood::Think
            } else {
                CompanionMood::Idle
            };
            let tr_comp_clicked = comp_renderer.draw(
                d2d,
                hits,
                "tr_comp",
                comp_r,
                25.0,
                &settings.avatar,
                settings.accent_hex(),
                custom_photo,
                comp_state,
                input,
            );
            CompanionRenderer::cycle_avatar_on_click(
                tr_comp_clicked,
                settings,
                custom_photo,
                &svc.store,
                &svc.ui,
            );

            d2d.draw_text(
                "Translate",
                Rect::new(notch_rect.x + 52.0, hdr_cy - 12.0, 180.0, 24.0),
                &TextStyle::default()
                    .size(15.0)
                    .semibold()
                    .color(Color::white(0.95))
                    .vcenter(),
            );

            let close_r = Rect::new(notch_rect.right() - 44.0, hdr_cy - 14.0, 28.0, 28.0);
            let ch_close = hits.register(
                "tr_close",
                close_r,
                CursorKind::Pointer,
                Some("Close (Esc)".to_string()),
                input,
            );
            d2d.fill_circle(
                close_r.center_x(),
                close_r.center_y(),
                14.0,
                Color::white(if ch_close.hovered { 0.16 } else { 0.08 }),
            );
            d2d.draw_icon(
                IconId::Close,
                Rect::new(
                    close_r.center_x() - 6.75,
                    close_r.center_y() - 6.75,
                    13.5,
                    13.5,
                ),
                Color::white(if ch_close.hovered { 0.96 } else { 0.78 }),
                2.0,
                1.0,
            );
            if ch_close.clicked {
                hits.focused_input = None;
                act.dismiss = true;
                return act;
            }

            let tog_r = Rect::new(close_r.x - 36.0, hdr_cy - 14.0, 28.0, 28.0);
            let ch_tog = hits.register(
                "tr_back_ask",
                tog_r,
                CursorKind::Pointer,
                Some(
                    crate::state::tr(settings.is_id(), "Back to Ask", "Kembali ke Ask")
                        .to_string(),
                ),
                input,
            );
            d2d.fill_circle(
                tog_r.center_x(),
                tog_r.center_y(),
                14.0,
                if ch_tog.hovered {
                    Color::rgb(37, 150, 255)
                } else {
                    Color::rgb(14, 132, 255)
                },
            );
            d2d.draw_icon(
                IconId::Languages,
                Rect::new(tog_r.center_x() - 7.5, tog_r.center_y() - 7.5, 15.0, 15.0),
                Color::white(0.98),
                1.95,
                1.0,
            );
            if ch_tog.clicked {
                act.switch_to_ask = true;
                return act;
            }

            // Language selector row: [ <  Source  > ]  (⇄)  [ <  Target  > ]
            let lang_y = notch_rect.y + 50.0;
            let swap_r = Rect::new(notch_rect.center_x() - 14.0, lang_y, 28.0, 28.0);
            let src_pill = Rect::new(
                notch_rect.x + 16.0,
                lang_y,
                (swap_r.x - 8.0 - (notch_rect.x + 16.0)).max(120.0),
                28.0,
            );
            let tgt_pill = Rect::new(
                swap_r.right() + 8.0,
                lang_y,
                (notch_rect.right() - 16.0 - (swap_r.right() + 8.0)).max(120.0),
                28.0,
            );

            let src_display = if src_lang == "auto" {
                if let Some(det) = detected_lang.as_deref() {
                    let dn = translate::lang_name(det);
                    if dn == "Unknown" {
                        "Auto".to_string()
                    } else {
                        format!("Auto · {}", dn)
                    }
                } else {
                    "Auto".to_string()
                }
            } else {
                translate::lang_name(src_lang).to_string()
            };
            let tgt_display = translate::lang_name(tgt_lang).to_string();

            let (src_delta, src_interacted) = draw_translate_lang_pill(
                d2d,
                hits,
                "tr_src",
                src_pill,
                &src_display,
                crate::state::tr(
                    settings.is_id(),
                    "Change source language (click or scroll)",
                    "Ubah bahasa sumber (klik atau gulir)",
                ),
                input,
            );
            let (tgt_delta, tgt_interacted) = draw_translate_lang_pill(
                d2d,
                hits,
                "tr_tgt",
                tgt_pill,
                &tgt_display,
                crate::state::tr(
                    settings.is_id(),
                    "Change target language (click or scroll)",
                    "Ubah bahasa tujuan (klik atau gulir)",
                ),
                input,
            );

            let ch_swap = hits.register(
                "tr_swap",
                swap_r,
                CursorKind::Pointer,
                Some(
                    crate::state::tr(settings.is_id(), "Swap languages", "Tukar bahasa")
                        .to_string(),
                ),
                input,
            );
            d2d.fill_circle(
                swap_r.center_x(),
                swap_r.center_y(),
                14.0,
                Color::white(if ch_swap.hovered { 0.16 } else { 0.08 }),
            );
            d2d.stroke_rounded_rect(swap_r, 14.0, 1.0, Color::white(0.08));
            d2d.draw_icon(
                IconId::ArrowLeftRight,
                Rect::new(swap_r.center_x() - 6.75, swap_r.center_y() - 6.75, 13.5, 13.5),
                Color::white(if ch_swap.hovered { 0.96 } else { 0.78 }),
                1.9,
                1.0,
            );

            let mut trigger_now = false;
            let mut keep_input_focus = src_interacted || tgt_interacted || ch_swap.clicked;

            if src_delta != 0 {
                let next = translate::cycle_source_lang(src_lang, tgt_lang, src_delta);
                *src_lang = next.to_string();
                *detected_lang = None;
                state.translate_src = src_lang.clone();
                if !state.translate_input.text.trim().is_empty() {
                    trigger_now = true;
                }
            }
            if tgt_delta != 0 {
                let next = translate::cycle_target_lang(tgt_lang, src_lang, tgt_delta);
                *tgt_lang = next.to_string();
                state.translate_tgt = tgt_lang.clone();
                if !state.translate_input.text.trim().is_empty() {
                    trigger_now = true;
                }
            }
            if ch_swap.clicked {
                let old_src = src_lang.clone();
                let old_tgt = tgt_lang.clone();
                let fallback_src = if old_tgt == "en" { "id" } else { "en" };
                let resolved_old_src = if old_src == "auto" {
                    detected_lang
                        .as_deref()
                        .filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case(&old_tgt))
                        .unwrap_or(fallback_src)
                        .to_string()
                } else {
                    old_src
                };
                *src_lang = old_tgt;
                *tgt_lang = resolved_old_src;
                *detected_lang = None;
                state.translate_src = src_lang.clone();
                state.translate_tgt = tgt_lang.clone();
                if *ok && !output.trim().is_empty() {
                    state.translate_input.set_text(output.clone());
                    output.clear();
                    state.translate_out_scroll.offset = 0.0;
                }
                if !state.translate_input.text.trim().is_empty() {
                    trigger_now = true;
                }
            }

            // Two side-by-side cards (Left: source input + char counter, Right: translated output + Copy pill)
            let card_y = notch_rect.y + 88.0;
            let card_h = 140.0;
            let gap = 12.0;
            let card_w = (notch_rect.w - 32.0 - gap) * 0.5;
            let left_card = Rect::new(notch_rect.x + 16.0, card_y, card_w, card_h);
            let right_card = Rect::new(left_card.right() + gap, card_y, card_w, card_h);

            let input_focused_before = hits.focused_input.as_deref() == Some("input:popup_translate_inp");
            d2d.fill_rounded_rect(left_card, 14.0, Color::rgb(18, 18, 22));
            d2d.stroke_rounded_rect(
                left_card,
                14.0,
                1.0,
                Color::white(if input_focused_before { 0.14 } else { 0.06 }),
            );
            d2d.fill_rounded_rect(right_card, 14.0, Color::rgb(18, 18, 22));
            d2d.stroke_rounded_rect(right_card, 14.0, 1.0, Color::white(0.06));

            let in_rect = Rect::new(
                left_card.x + 12.0,
                left_card.y + 8.0,
                left_card.w - 24.0,
                left_card.h - 34.0,
            );
            let mut tr_box_style = TextInputStyle::borderless();
            tr_box_style.pad_left = 0.0;
            tr_box_style.pad_right = 0.0;
            let tr_in_st = TextStyle::default()
                .size(13.5)
                .color(Color::white(0.94))
                .line_height(19.5);
            let ia = state.translate_input.draw_styled(
                d2d,
                hits,
                "popup_translate_inp",
                in_rect,
                crate::state::tr(
                    settings.is_id(),
                    "Type or paste text...",
                    "Ketik atau tempel teks...",
                ),
                false,
                Some(tr_in_st),
                &tr_box_style,
                input,
            );

            let char_count = state.translate_input.text.chars().count();
            d2d.draw_text(
                &format!("{} / 800", char_count),
                Rect::new(
                    left_card.x + 12.0,
                    left_card.bottom() - 22.0,
                    left_card.w - 24.0,
                    16.0,
                ),
                &TextStyle::default()
                    .size(10.5)
                    .color(if char_count >= 800 {
                        Color::rgb(248, 113, 113)
                    } else {
                        Color::white(0.36)
                    })
                    .right()
                    .vcenter(),
            );

            // Right card output
            let out_rect = Rect::new(
                right_card.x + 12.0,
                right_card.y + 12.0,
                right_card.w - 24.0,
                right_card.h - 48.0,
            );
            let out_st = TextStyle::default()
                .size(13.5)
                .color(if !*ok {
                    Color::rgb(248, 113, 113)
                } else if *loading {
                    Color::white(0.50)
                } else {
                    Color::white(0.94)
                })
                .line_height(19.5);

            if *loading && output.is_empty() {
                d2d.draw_text(
                    crate::state::tr(settings.is_id(), "Translating...", "Menerjemahkan..."),
                    out_rect,
                    &TextStyle::default()
                        .size(13.5)
                        .color(Color::white(0.42))
                        .line_height(19.5),
                );
            } else if output.is_empty() {
                d2d.draw_text(
                    crate::state::tr(
                        settings.is_id(),
                        "Translation appears here...",
                        "Hasil terjemahan muncul di sini...",
                    ),
                    out_rect,
                    &TextStyle::default()
                        .size(13.5)
                        .color(Color::white(0.24))
                        .line_height(19.5),
                );
            } else {
                let (_, ch) = d2d.measure_text(output, out_rect.w - 6.0, &out_st);
                state.translate_out_scroll.update_bounds(out_rect.h, ch + 4.0, input);
                state.translate_out_scroll.handle_wheel(out_rect, false, input);
                d2d.push_clip_rect(out_rect);
                d2d.draw_text(
                    output,
                    Rect::new(
                        out_rect.x,
                        out_rect.y - state.translate_out_scroll.offset,
                        out_rect.w - 6.0,
                        ch + 4.0,
                    ),
                    &out_st,
                );
                d2d.pop_clip_rect();
                state.translate_out_scroll.draw_v_bar(d2d, out_rect, input);
            }

            let copy_r = Rect::new(
                right_card.right() - 74.0,
                right_card.bottom() - 34.0,
                64.0,
                26.0,
            );
            let can_copy = *ok && !output.trim().is_empty();
            let is_copied = input.now_ms < state.translate_copied_until_ms;
            let ch_copy = hits.register(
                "tr_copy",
                copy_r,
                if can_copy {
                    CursorKind::Pointer
                } else {
                    CursorKind::Arrow
                },
                if can_copy {
                    Some(
                        crate::state::tr(settings.is_id(), "Copy translation", "Salin terjemahan")
                            .to_string(),
                    )
                } else {
                    None
                },
                input,
            );
            d2d.fill_rounded_rect(
                copy_r,
                13.0,
                if is_copied {
                    Color::rgba(52, 211, 153, 0.18)
                } else if can_copy {
                    Color::white(if ch_copy.hovered { 0.18 } else { 0.11 })
                } else {
                    Color::white(0.05)
                },
            );
            d2d.draw_text(
                if is_copied { "✓ Copied" } else { "Copy" },
                copy_r,
                &TextStyle::default()
                    .size(11.5)
                    .semibold()
                    .color(if is_copied {
                        Color::rgb(52, 211, 153)
                    } else if can_copy {
                        Color::white(0.92)
                    } else {
                        Color::white(0.32)
                    })
                    .center()
                    .vcenter(),
            );
            if ch_copy.clicked {
                if can_copy {
                    clipboard::copy_text(output);
                    state.translate_copied_until_ms = input.now_ms + 1500;
                }
                keep_input_focus = true;
            }

            // Footer caption
            let eng_name = if provider.is_empty() {
                "Google Translate"
            } else {
                provider.as_str()
            };
            let footer_txt = if src_lang == "auto" {
                if let Some(det) = detected_lang.as_deref() {
                    let dn = translate::lang_name(det);
                    if dn != "Unknown" {
                        format!(
                            "Translated by {} ({}) · Ctrl+Z undo · Ctrl+Shift+Z redo",
                            eng_name, dn
                        )
                    } else {
                        format!(
                            "Translated by {} · Ctrl+Z undo · Ctrl+Shift+Z redo",
                            eng_name
                        )
                    }
                } else {
                    format!(
                        "Translated by {} · Ctrl+Z undo · Ctrl+Shift+Z redo",
                        eng_name
                    )
                }
            } else {
                format!(
                    "Translated by {} · Ctrl+Z undo · Ctrl+Shift+Z redo",
                    eng_name
                )
            };
            d2d.draw_text(
                &footer_txt,
                Rect::new(notch_rect.x + 16.0, notch_rect.y + 236.0, notch_rect.w - 32.0, 18.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(Color::white(0.40))
                    .vcenter()
                    .ellipsis(),
            );

            if keep_input_focus {
                hits.focused_input = Some("input:popup_translate_inp".to_string());
                state.translate_input.focused = true;
            }

            if ia.escaped || esc_pressed {
                hits.focused_input = None;
                act.dismiss = true;
                return act;
            }

            if ia.changed {
                if state.translate_input.text.trim().is_empty() {
                    output.clear();
                    *detected_lang = None;
                    *loading = false;
                    *ok = true;
                    *pending_since_ms = None;
                    state.translate_out_scroll.offset = 0.0;
                    state.next_translate_id += 1;
                    *req_id = state.next_translate_id;
                } else {
                    *pending_since_ms = Some(input.now_ms);
                }
            }

            let debounce_ready =
                pending_since_ms.is_some_and(|t| input.now_ms.saturating_sub(t) >= 320);
            if (ia.submitted || trigger_now || debounce_ready)
                && !state.translate_input.text.trim().is_empty()
            {
                *pending_since_ms = None;
                state.next_translate_id += 1;
                let rid = state.next_translate_id;
                *req_id = rid;
                *loading = true;
                let text_q = state.translate_input.text.clone();
                let src_q = src_lang.clone();
                let tgt_q = tgt_lang.clone();
                let ui = svc.ui.clone();
                svc.rt.spawn(async move {
                    match translate::translate_text(&text_q, &src_q, &tgt_q).await {
                        Ok(res) => {
                            ui.send(UiEvent::TranslateResult {
                                req_id: rid,
                                ok: true,
                                translated: res.translated,
                                detected_lang: res.detected_lang,
                                provider: res.provider,
                            });
                        }
                        Err(err) => {
                            ui.send(UiEvent::TranslateResult {
                                req_id: rid,
                                ok: false,
                                translated: err,
                                detected_lang: None,
                                provider: "Google Translate".to_string(),
                            });
                        }
                    }
                });
            }
        }

        PopupState::Voice {
            status,
            text,
            transcript,
            rms,
            steps,
            live,
            ..
        } => {
            let listening = is_voice_listening(status);
            let speaking =
                status.eq_ignore_ascii_case("speaking") || status.eq_ignore_ascii_case("Berbicara");
            let transcribing = status.eq_ignore_ascii_case("transcribing")
                || status.eq_ignore_ascii_case("Mentranskripsi");
            let done = is_voice_done(status);
            let err = is_voice_error(status);

            if listening {
                let comp_r = Rect::new(notch_rect.x + 18.0, notch_rect.center_y() - 16.0, 32.0, 32.0);
                comp_state.mood = CompanionMood::Hop;
                let v_clicked = comp_renderer.draw(
                    d2d,
                    hits,
                    "voice_comp",
                    comp_r,
                    30.0,
                    &settings.avatar,
                    settings.accent_hex(),
                    custom_photo,
                    comp_state,
                    input,
                );
                CompanionRenderer::cycle_avatar_on_click(
                    v_clicked,
                    settings,
                    custom_photo,
                    &svc.store,
                    &svc.ui,
                );

                let stop_r = Rect::new(notch_rect.right() - 42.0, notch_rect.center_y() - 14.0, 28.0, 28.0);
                let kb_r = Rect::new(stop_r.x - 34.0, notch_rect.center_y() - 14.0, 28.0, 28.0);
                // Shared 5-bar real-time RMS spectrum + lit mic indicator (silence = flat, voice = live)
                let spec_r = Rect::new(kb_r.x - 42.0, notch_rect.center_y() - 10.0, 32.0, 20.0);
                crate::ui::widgets::draw_mic_spectrum(
                    d2d,
                    spec_r,
                    rms,
                    true,
                    Color::rgb(52, 211, 153),
                );
                let mic_badge_r = Rect::new(spec_r.x - 22.0, notch_rect.center_y() - 9.0, 18.0, 18.0);
                d2d.fill_circle(
                    mic_badge_r.center_x(),
                    mic_badge_r.center_y(),
                    9.0,
                    Color::rgba(52, 211, 153, 0.16),
                );
                d2d.draw_icon(
                    IconId::Mic,
                    Rect::new(
                        mic_badge_r.center_x() - 5.5,
                        mic_badge_r.center_y() - 5.5,
                        11.0,
                        11.0,
                    ),
                    Color::rgb(52, 211, 153),
                    1.9,
                    1.0,
                );

                let t = input.now_ms as f32 / 1000.0;
                let lbl_x = if *live {
                    let dx = comp_r.right() + 11.0;
                    let dy = notch_rect.center_y();
                    let pulse = 0.45 + 0.45 * (t * 4.0).sin().abs();
                    d2d.fill_circle(dx, dy, 5.5, Color::rgb(52, 211, 153).with_alpha(pulse * 0.35));
                    d2d.fill_circle(dx, dy, 3.0, Color::rgb(52, 211, 153));
                    comp_r.right() + 20.0
                } else {
                    comp_r.right() + 12.0
                };
                let lbl_r = Rect::new(
                    lbl_x,
                    notch_rect.y + 4.0,
                    (mic_badge_r.x - lbl_x - 8.0).max(70.0),
                    notch_rect.h - 10.0,
                );
                d2d.draw_text(
                    if *live { "Live listening..." } else { "Listening..." },
                    lbl_r,
                    &TextStyle::default()
                        .size(14.5)
                        .medium()
                        .color(Color::white(0.78))
                        .vcenter()
                        .ellipsis(),
                );

                let kh = hits.register(
                    "voice_to_ask",
                    kb_r,
                    CursorKind::Pointer,
                    Some("Type command (Ask AI)".to_string()),
                    input,
                );
                d2d.fill_circle(
                    kb_r.center_x(),
                    kb_r.center_y(),
                    14.0,
                    Color::white(if kh.hovered { 0.16 } else { 0.08 }),
                );
                d2d.draw_icon(
                    IconId::Keyboard,
                    Rect::new(kb_r.center_x() - 7.0, kb_r.center_y() - 7.0, 14.0, 14.0),
                    Color::white(if kh.hovered { 0.94 } else { 0.72 }),
                    2.0,
                    1.0,
                );
                if kh.clicked {
                    svc.stop_all_voice();
                    svc.ui.send(UiEvent::VoiceLiveActive(false));
                    act.switch_to_ask = true;
                    return act;
                }

                let sh = hits.register(
                    "voice_listen_stop",
                    stop_r,
                    CursorKind::Pointer,
                    Some("Stop Live Voice (Esc)".to_string()),
                    input,
                );
                d2d.fill_circle(
                    stop_r.center_x(),
                    stop_r.center_y(),
                    14.0,
                    if sh.hovered {
                        Color::rgba(239, 68, 68, 0.30)
                    } else {
                        Color::white(0.08)
                    },
                );
                d2d.fill_rounded_rect(
                    Rect::new(stop_r.center_x() - 3.8, stop_r.center_y() - 3.8, 7.6, 7.6),
                    1.5,
                    Color::white(if sh.hovered { 0.98 } else { 0.80 }),
                );
                if sh.clicked {
                    svc.stop_all_voice();
                    svc.ui.send(UiEvent::VoiceLiveActive(false));
                    act.dismiss = true;
                    return act;
                }
            } else {
                let comp_r = Rect::new(notch_rect.x + 18.0, notch_rect.center_y() - 15.0, 30.0, 30.0);
                comp_state.mood = if speaking {
                    CompanionMood::Speaking
                } else if done {
                    CompanionMood::Idle
                } else {
                    CompanionMood::Think
                };
                let v_clicked = comp_renderer.draw(
                    d2d,
                    hits,
                    "voice_comp",
                    comp_r,
                    28.0,
                    &settings.avatar,
                    settings.accent_hex(),
                    custom_photo,
                    comp_state,
                    input,
                );
                CompanionRenderer::cycle_avatar_on_click(
                    v_clicked,
                    settings,
                    custom_photo,
                    &svc.store,
                    &svc.ui,
                );

                let stop_r = Rect::new(notch_rect.right() - 46.0, notch_rect.center_y() - 15.0, 30.0, 30.0);
                let sh = hits.register(
                    "voice_stop_close",
                    stop_r,
                    CursorKind::Pointer,
                    Some((if done || err { "Close (Esc)" } else { "Stop (Esc)" }).to_string()),
                    input,
                );
                d2d.fill_circle(
                    stop_r.center_x(),
                    stop_r.center_y(),
                    15.0,
                    Color::white(if sh.hovered { 0.16 } else { 0.08 }),
                );
                if done || err {
                    d2d.draw_icon(
                        IconId::Close,
                        Rect::new(stop_r.center_x() - 6.0, stop_r.center_y() - 6.0, 12.0, 12.0),
                        Color::white(0.85),
                        2.0,
                        1.0,
                    );
                } else {
                    d2d.fill_rounded_rect(
                        Rect::new(stop_r.center_x() - 4.0, stop_r.center_y() - 4.0, 8.0, 8.0),
                        1.5,
                        Color::white(0.92),
                    );
                }
                if sh.clicked {
                    svc.stop_all_voice();
                    svc.ui.send(UiEvent::VoiceLiveActive(false));
                    act.dismiss = true;
                    return act;
                }

                let lx = comp_r.right() + 10.0;
                let lw = (stop_r.x - lx - 12.0).max(120.0);
                let waiting_approval = status.to_lowercase().contains("izin");

                // Top quote strictly holds the user's spoken transcript (never raw PowerShell commands).
                let top_quote = if !transcript.trim().is_empty() {
                    format!("“{}”", transcript.trim())
                } else if transcribing {
                    if *live {
                        "Live Voice".to_string()
                    } else {
                        "Voice AI".to_string()
                    }
                } else {
                    String::new()
                };

                let last_step = steps
                    .iter()
                    .rfind(|s| !s.label.trim().is_empty());
                let cmd_running = last_step
                    .map(|s| matches!(s.state, StepProgress::Active))
                    .unwrap_or(false);
                let show_body = done || err || (speaking && !text.trim().is_empty());

                // Calculate vertical centering for compact non-body states
                let mut cur_y = if show_body {
                    notch_rect.y + 12.0
                } else {
                    let quote_h = if top_quote.is_empty() { 0.0 } else { 19.0 };
                    let cmd_h = if last_step.is_some() { 26.0 } else { 0.0 };
                    let think_h = if cmd_running { 0.0 } else { 24.0 };
                    let gap = if last_step.is_some() && !cmd_running { 4.0 } else { 0.0 };
                    let total_h = quote_h + cmd_h + gap + think_h;
                    (notch_rect.center_y() - total_h * 0.5).max(notch_rect.y + 11.0)
                };

                if !top_quote.is_empty() {
                    d2d.draw_text(
                        &top_quote,
                        Rect::new(lx, cur_y, lw, 16.0),
                        &TextStyle::default()
                            .size(11.0)
                            .color(Color::white(0.45))
                            .vcenter()
                            .ellipsis(),
                    );
                    cur_y += 19.0;
                }

                // Chat AI-style `$ command` pill with amber spinning box or ✓ Done / × Gagal
                if let Some(stp) = last_step {
                    let pr = Rect::new(lx, cur_y, lw, 24.0);
                    d2d.fill_rounded_rect(pr, 8.0, Color::rgb(20, 20, 24));
                    d2d.stroke_rounded_rect(pr, 8.0, 1.0, Color::white(0.09));
                    let is_act = matches!(stp.state, StepProgress::Active);
                    let status_w = if is_act { 28.0 } else { 66.0 };
                    d2d.draw_text(
                        &format!("$ {}", stp.label),
                        Rect::new(pr.x + 8.0, pr.y, (pr.w - status_w - 14.0).max(40.0), pr.h),
                        &TextStyle::default()
                            .size(10.5)
                            .mono()
                            .color(Color::white(0.86))
                            .vcenter()
                            .ellipsis(),
                    );
                    match stp.state {
                        StepProgress::Active => {
                            d2d.draw_spinning_box(
                                pr.right() - 15.0,
                                pr.center_y(),
                                8.5,
                                input.now_ms,
                                Color::rgb(251, 191, 36),
                            );
                        }
                        StepProgress::Done => {
                            d2d.draw_text(
                                "✓ Done",
                                Rect::new(pr.right() - status_w - 6.0, pr.y, status_w, pr.h),
                                &TextStyle::default()
                                    .size(10.0)
                                    .semibold()
                                    .color(Color::rgb(52, 211, 153))
                                    .right()
                                    .vcenter(),
                            );
                        }
                        StepProgress::Failed => {
                            d2d.draw_text(
                                "× Failed",
                                Rect::new(pr.right() - status_w - 6.0, pr.y, status_w, pr.h),
                                &TextStyle::default()
                                    .size(10.0)
                                    .semibold()
                                    .color(Color::rgb(248, 113, 113))
                                    .right()
                                    .vcenter(),
                            );
                        }
                        StepProgress::Pending => {
                            d2d.draw_text(
                                "Pending",
                                Rect::new(pr.right() - status_w - 6.0, pr.y, status_w, pr.h),
                                &TextStyle::default()
                                    .size(10.0)
                                    .semibold()
                                    .color(Color::rgb(251, 191, 36))
                                    .right()
                                    .vcenter(),
                            );
                        }
                    }
                    cur_y += 28.0;
                }

                if show_body {
                    let body_txt = if text.trim().is_empty() {
                        status.as_str()
                    } else {
                        text.as_str()
                    };
                    let body_r = Rect::new(
                        lx,
                        cur_y,
                        lw,
                        (notch_rect.bottom() - 12.0 - cur_y).max(20.0),
                    );
                    let st = TextStyle::default()
                        .size(12.5)
                        .semibold()
                        .color(if err {
                            Color::rgb(255, 110, 90)
                        } else {
                            Color::white(0.94)
                        })
                        .line_height(17.0);
                    let (_, ch) = d2d.measure_text(body_txt, body_r.w - 4.0, &st);
                    state.voice_scroll.update_bounds(body_r.h, ch + 2.0, input);
                    state.voice_scroll.handle_wheel(body_r, false, input);
                    d2d.push_clip_rect(body_r);
                    d2d.draw_text(
                        body_txt,
                        Rect::new(
                            body_r.x,
                            body_r.y - state.voice_scroll.offset,
                            body_r.w - 4.0,
                            ch + 2.0,
                        ),
                        &st,
                    );
                    d2d.pop_clip_rect();
                    state.voice_scroll.draw_v_bar(d2d, body_r, input);
                } else if !cmd_running {
                    // Chat AI-style Thinking / Transcribing pill with amber spinning box
                    let (lbl, pill_w) = if transcribing {
                        ("Transcribing...", 128.0_f32)
                    } else if waiting_approval {
                        ("Waiting approval...", 138.0_f32)
                    } else if speaking {
                        ("Speaking...", 112.0_f32)
                    } else {
                        ("Thinking", 98.0_f32)
                    };
                    let tb = Rect::new(lx, cur_y, pill_w.min(lw), 24.0);
                    d2d.fill_rounded_rect(tb, 8.0, Color::rgb(20, 20, 24));
                    d2d.stroke_rounded_rect(tb, 8.0, 1.0, Color::white(0.09));
                    d2d.draw_spinning_box(
                        tb.x + 14.0,
                        tb.center_y(),
                        8.5,
                        input.now_ms,
                        if speaking { accent } else { Color::rgb(251, 191, 36) },
                    );
                    d2d.draw_text(
                        lbl,
                        Rect::new(tb.x + 26.0, tb.y, (tb.w - 32.0).max(40.0), tb.h),
                        &TextStyle::default()
                            .size(10.5)
                            .color(Color::white(0.72))
                            .vcenter()
                            .ellipsis(),
                    );
                }
            }
        }

        PopupState::WhisperSetup { .. } => {
            let pad_x = 14.0;
            let top_y = notch_rect.y + if privacy.mic || privacy.camera { 20.0 } else { 14.0 };
            let comp_r = Rect::new(notch_rect.x + pad_x, top_y, 44.0, 44.0);
            comp_state.mood = CompanionMood::Idle;
            let ws_comp_clicked = comp_renderer.draw(
                d2d,
                hits,
                "ws_comp",
                comp_r,
                44.0,
                &settings.avatar,
                settings.accent_hex(),
                custom_photo,
                comp_state,
                input,
            );
            CompanionRenderer::cycle_avatar_on_click(
                ws_comp_clicked,
                settings,
                custom_photo,
                &svc.store,
                &svc.ui,
            );

            let btn_w = 84.0;
            let btn_h = 26.0;
            let btn_x = notch_rect.right() - pad_x - btn_w;

            // Download button (top right: solid white pill -> Settings -> Voice dual CPU/CUDA picker)
            let dl_r = Rect::new(btn_x, top_y + 2.0, btn_w, btn_h);
            let dh = hits.register(
                "ws_download",
                dl_r,
                CursorKind::Pointer,
                Some("Open voice model download settings (CPU / CUDA)".to_string()),
                input,
            );
            d2d.fill_rounded_rect(
                dl_r,
                13.0,
                Color::white(if dh.hovered { 0.88 } else { 1.0 }),
            );
            d2d.draw_text(
                "Download",
                dl_r,
                &TextStyle::default()
                    .size(11.0)
                    .semibold()
                    .color(Color::rgb(0, 0, 0))
                    .center()
                    .vcenter()
                    .nowrap(),
            );
            if dh.clicked {
                act.open_voice_settings = true;
            }

            // Chat button (bottom right: outlined dark pill -> Chat AI tab)
            let chat_r = Rect::new(btn_x, dl_r.bottom() + 6.0, btn_w, btn_h);
            let ch = hits.register(
                "ws_chat",
                chat_r,
                CursorKind::Pointer,
                Some("Open Chat AI tab".to_string()),
                input,
            );
            if ch.hovered {
                d2d.fill_rounded_rect(chat_r, 13.0, Color::white(0.08));
            }
            d2d.stroke_rounded_rect(
                chat_r,
                13.0,
                1.0,
                Color::white(if ch.hovered { 0.36 } else { 0.20 }),
            );
            d2d.draw_text(
                "Chat",
                chat_r,
                &TextStyle::default()
                    .size(11.0)
                    .semibold()
                    .color(Color::white(0.90))
                    .center()
                    .vcenter()
                    .nowrap(),
            );
            if ch.clicked {
                act.open_chat = true;
            } else if esc_pressed {
                act.dismiss = true;
            }

            // Middle info column
            let mid_x = comp_r.right() + 10.0;
            let mid_w = (btn_x - mid_x - 10.0).max(120.0);
            d2d.draw_text(
                "WHISPER VOICE MODEL",
                Rect::new(mid_x, top_y, mid_w, 13.0),
                &TextStyle::default()
                    .size(9.0)
                    .bold()
                    .color(Color::rgba(125, 211, 252, 0.88))
                    .vcenter()
                    .nowrap(),
            );
            d2d.draw_text(
                "Voice Model Not Installed",
                Rect::new(mid_x, top_y + 15.0, mid_w, 18.0),
                &TextStyle::default()
                    .size(13.0)
                    .semibold()
                    .color(Color::white(1.0))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                "Click Download to choose CPU/CUDA, or Chat.",
                Rect::new(mid_x, top_y + 35.0, mid_w, 32.0),
                &TextStyle::default()
                    .size(11.0)
                    .line_height(15.0)
                    .color(Color::white(0.58)),
            );
        }

        PopupState::UpdateAvailable { info, .. } => {
            let is_id = settings.is_id();
            let pad_x = 14.0;
            let top_y = notch_rect.y + if privacy.mic || privacy.camera { 20.0 } else { 14.0 };
            let comp_r = Rect::new(notch_rect.x + pad_x, top_y, 44.0, 44.0);
            comp_state.mood = CompanionMood::Idle;
            let upd_comp_clicked = comp_renderer.draw(
                d2d,
                hits,
                "upd_comp",
                comp_r,
                44.0,
                &settings.avatar,
                settings.accent_hex(),
                custom_photo,
                comp_state,
                input,
            );
            CompanionRenderer::cycle_avatar_on_click(
                upd_comp_clicked,
                settings,
                custom_photo,
                &svc.store,
                &svc.ui,
            );

            let btn_w = 84.0;
            let btn_h = 26.0;
            let btn_x = notch_rect.right() - pad_x - btn_w;

            // Update button (top right: solid white pill -> opens App Updates in Settings)
            let upd_r = Rect::new(btn_x, top_y + 2.0, btn_w, btn_h);
            let uh = hits.register(
                "upd_pop_open",
                upd_r,
                CursorKind::Pointer,
                Some(
                    crate::state::tr(
                        is_id,
                        "Open App Updates in Settings",
                        "Buka Update Aplikasi di Settings",
                    )
                    .to_string(),
                ),
                input,
            );
            d2d.fill_rounded_rect(
                upd_r,
                13.0,
                Color::white(if uh.hovered { 0.88 } else { 1.0 }),
            );
            d2d.draw_text(
                "Update",
                upd_r,
                &TextStyle::default()
                    .size(11.0)
                    .semibold()
                    .color(Color::rgb(0, 0, 0))
                    .center()
                    .vcenter()
                    .nowrap(),
            );
            if uh.clicked {
                act.open_update_settings = true;
                act.dismiss = true;
            }

            // Later button (bottom right: outlined dark pill -> dismiss)
            let later_r = Rect::new(btn_x, upd_r.bottom() + 6.0, btn_w, btn_h);
            let lh = hits.register("upd_pop_later", later_r, CursorKind::Pointer, None, input);
            if lh.hovered {
                d2d.fill_rounded_rect(later_r, 13.0, Color::white(0.08));
            }
            d2d.stroke_rounded_rect(
                later_r,
                13.0,
                1.0,
                Color::white(if lh.hovered { 0.36 } else { 0.20 }),
            );
            d2d.draw_text(
                crate::state::tr(is_id, "Later", "Nanti"),
                later_r,
                &TextStyle::default()
                    .size(11.0)
                    .semibold()
                    .color(Color::white(0.90))
                    .center()
                    .vcenter()
                    .nowrap(),
            );
            if lh.clicked {
                act.dismiss = true;
            }

            let mid_x = comp_r.right() + 10.0;
            let mid_w = (btn_x - mid_x - 10.0).max(120.0);
            d2d.draw_text(
                crate::state::tr(is_id, "UPDATE AVAILABLE", "UPDATE TERSEDIA"),
                Rect::new(mid_x, top_y, mid_w, 13.0),
                &TextStyle::default()
                    .size(9.0)
                    .bold()
                    .color(Color::rgba(110, 231, 183, 0.92))
                    .vcenter()
                    .nowrap(),
            );
            d2d.draw_text(
                &format!(
                    "SelaBar v{} {}",
                    info.version,
                    crate::state::tr(is_id, "is ready!", "siap dipasang!")
                ),
                Rect::new(mid_x, top_y + 15.0, mid_w, 18.0),
                &TextStyle::default()
                    .size(13.0)
                    .semibold()
                    .color(Color::white(1.0))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                crate::state::tr(
                    is_id,
                    "Click Update to download & install from GitHub.",
                    "Klik Update untuk download & install dari GitHub.",
                ),
                Rect::new(mid_x, top_y + 35.0, mid_w, 32.0),
                &TextStyle::default()
                    .size(11.0)
                    .line_height(15.0)
                    .color(Color::white(0.58)),
            );
        }

        PopupState::Approval { req, .. } => {
            let is_id = settings.is_id();
            let pad_x = 14.0;
            let top_y = notch_rect.y + if privacy.mic || privacy.camera { 20.0 } else { 14.0 };
            let is_internal = svc.approval.has_pending(&req.id)
                || req.id.starts_with("dn-local-")
                || req.id.starts_with("sb-local-");
            let (badge_lbl, badge_col) = approval_provider_badge(req, is_internal);

            if !req.options.is_empty() {
                // ---- INTERACTIVE MULTI-OPTION QUESTION CARD (Claude / Codex / OpenCode / AGY) ----
                let comp_r = Rect::new(notch_rect.x + pad_x, top_y, 32.0, 32.0);
                comp_state.mood = CompanionMood::Think;
                let appr_comp_clicked = comp_renderer.draw(
                    d2d,
                    hits,
                    "appr_comp",
                    comp_r,
                    30.0,
                    &settings.avatar,
                    settings.accent_hex(),
                    custom_photo,
                    comp_state,
                    input,
                );
                CompanionRenderer::cycle_avatar_on_click(
                    appr_comp_clicked,
                    settings,
                    custom_photo,
                    &svc.store,
                    &svc.ui,
                );

                // Close / dismiss button top-right
                let close_r = Rect::new(notch_rect.right() - pad_x - 24.0, top_y + 2.0, 24.0, 24.0);
                let ch = hits.register(
                    "appr_q_dismiss",
                    close_r,
                    CursorKind::Pointer,
                    Some("Dismiss (Esc)".to_string()),
                    input,
                );
                d2d.fill_circle(
                    close_r.center_x(),
                    close_r.center_y(),
                    11.0,
                    Color::white(if ch.hovered { 0.16 } else { 0.08 }),
                );
                d2d.draw_text(
                    "×",
                    close_r,
                    &TextStyle::default()
                        .size(13.0)
                        .color(Color::white(if ch.hovered { 0.96 } else { 0.68 }))
                        .center()
                        .vcenter(),
                );
                if ch.clicked || esc_pressed {
                    if req.mirror_mode {
                        svc.pipe.dismiss_mirror(&req.id);
                    } else if !svc.approval.respond(&req.id, "deny") {
                        svc.pipe.respond(&req.id, "dismiss");
                    }
                    act.dismiss = true;
                }

                let hdr_x = comp_r.right() + 10.0;
                let hdr_w = (close_r.x - hdr_x - 8.0).max(120.0);
                let q_lbl_st = TextStyle::default()
                    .size(8.8)
                    .bold()
                    .color(Color::white(0.50))
                    .vcenter()
                    .nowrap();
                let (qlw, _) = d2d.measure_text("AGENT QUESTION", hdr_w, &q_lbl_st);
                let qlw = qlw.ceil().min(hdr_w - 44.0).max(60.0);
                d2d.draw_text(
                    "AGENT QUESTION",
                    Rect::new(hdr_x, top_y, qlw + 2.0, 14.0),
                    &q_lbl_st,
                );
                let badge_x = hdr_x + qlw + 8.0;
                let avail_bw = (hdr_x + hdr_w - badge_x).max(36.0);
                let badge_st = TextStyle::default().size(8.5).bold();
                let (btw, _) = d2d.measure_text(&badge_lbl, avail_bw, &badge_st);
                let bw = (btw + 10.0).min(avail_bw).max(36.0);
                let badge_r = Rect::new(badge_x, top_y, bw, 14.0);
                d2d.fill_rounded_rect(badge_r, 4.0, badge_col.with_alpha(0.18));
                d2d.stroke_rounded_rect(badge_r, 4.0, 1.0, badge_col.with_alpha(0.48));
                d2d.draw_text(
                    &badge_lbl,
                    badge_r,
                    &TextStyle::default()
                        .size(8.5)
                        .bold()
                        .color(badge_col)
                        .center()
                        .vcenter()
                        .ellipsis(),
                );

                let title_txt = if req.title.is_empty() {
                    "Pilih salah satu opsi:"
                } else {
                    req.title.as_str()
                };
                let title_st = TextStyle::default()
                    .size(12.5)
                    .semibold()
                    .color(Color::white(0.96))
                    .line_height(16.5);
                let (_, title_h) = d2d.measure_text(title_txt, hdr_w, &title_st);
                let th_clamped = title_h.clamp(18.0, 38.0);
                d2d.draw_text(
                    title_txt,
                    Rect::new(hdr_x, top_y + 16.0, hdr_w, th_clamped),
                    &title_st.ellipsis(),
                );

                let mut opt_y = top_y + 16.0 + th_clamped + 10.0;
                let opt_x = notch_rect.x + pad_x;
                let opt_w = notch_rect.w - pad_x * 2.0;
                let effective_status = if req.mirror_status != crate::events::MirrorCardStatus::None
                {
                    req.mirror_status
                } else if req.multi_select || req.question_count > 1 {
                    crate::events::MirrorCardStatus::AnswerInAntigravityApp
                } else {
                    crate::events::MirrorCardStatus::None
                };
                let options_locked = effective_status != crate::events::MirrorCardStatus::None
                    || req.multi_select
                    || req.question_count > 1;

                if effective_status != crate::events::MirrorCardStatus::None {
                    let (hint_text, hcol) = match effective_status {
                        crate::events::MirrorCardStatus::SendingToAntigravity => (
                            crate::state::tr(
                                is_id,
                                "Sending to Antigravity...",
                                "Mengirim ke Antigravity...",
                            ),
                            Color::rgb(125, 211, 252),
                        ),
                        crate::events::MirrorCardStatus::AnswerInAntigravityApp => (
                            crate::state::tr(
                                is_id,
                                "Answer in the Antigravity app",
                                "Jawab di aplikasi Antigravity",
                            ),
                            Color::rgb(251, 191, 36),
                        ),
                        crate::events::MirrorCardStatus::AnswerInAntigravityTerminal => (
                            crate::state::tr(
                                is_id,
                                "Answer in Antigravity terminal",
                                "Jawab di terminal Antigravity",
                            ),
                            Color::rgb(251, 191, 36),
                        ),
                        crate::events::MirrorCardStatus::None => ("", Color::rgb(251, 191, 36)),
                    };
                    let hr = Rect::new(opt_x, opt_y, opt_w, 20.0);
                    d2d.fill_rounded_rect(hr, 6.0, hcol.with_alpha(0.14));
                    d2d.stroke_rounded_rect(hr, 6.0, 1.0, hcol.with_alpha(0.36));
                    d2d.draw_text(
                        hint_text,
                        Rect::new(hr.x + 8.0, hr.y, hr.w - 16.0, hr.h),
                        &TextStyle::default()
                            .size(10.0)
                            .semibold()
                            .color(hcol)
                            .vcenter()
                            .nowrap()
                            .ellipsis(),
                    );
                    opt_y += 26.0;
                }

                let has_desc = req.options.iter().take(6).any(|o| !o.description.is_empty());
                let row_h = if has_desc { 42.0 } else { 32.0 };

                let mut chosen: Option<(usize, String, String)> = None;
                for (idx, opt) in req.options.iter().take(6).enumerate() {
                    let row_r = Rect::new(opt_x, opt_y, opt_w, row_h);
                    let oh = if options_locked {
                        crate::ui::widgets::HitResult::default()
                    } else {
                        hits.register(
                            format!("appr_opt_{}", idx),
                            row_r,
                            CursorKind::Pointer,
                            Some(format!(
                                "{} {}",
                                crate::state::tr(is_id, "Press", "Tekan"),
                                idx + 1
                            )),
                            input,
                        )
                    };
                    let dim = if options_locked { 0.62 } else { 1.0 };
                    d2d.fill_rounded_rect(
                        row_r,
                        10.0,
                        if oh.hovered {
                            badge_col.with_alpha(0.22)
                        } else {
                            Color::white(0.065 * dim)
                        },
                    );
                    d2d.stroke_rounded_rect(
                        row_r,
                        10.0,
                        1.0,
                        if oh.hovered {
                            badge_col.with_alpha(0.75)
                        } else {
                            Color::white(0.12 * dim)
                        },
                    );
                    // Numbered pill [1]..[6]
                    let num_r = Rect::new(row_r.x + 8.0, row_r.center_y() - 9.0, 18.0, 18.0);
                    d2d.fill_rounded_rect(
                        num_r,
                        5.0,
                        if oh.hovered {
                            badge_col
                        } else {
                            Color::white(0.12 * dim)
                        },
                    );
                    d2d.draw_text(
                        &format!("{}", idx + 1),
                        num_r,
                        &TextStyle::default()
                            .size(9.5)
                            .bold()
                            .color(if oh.hovered {
                                Color::rgb(12, 12, 16)
                            } else {
                                Color::white(0.86 * dim)
                            })
                            .center()
                            .vcenter(),
                    );

                    let tx = num_r.right() + 9.0;
                    let tw = (row_r.right() - tx - 10.0).max(40.0);
                    if has_desc && !opt.description.is_empty() {
                        d2d.draw_text(
                            &opt.label,
                            Rect::new(tx, row_r.y + 5.0, tw, 17.0),
                            &TextStyle::default()
                                .size(11.5)
                                .semibold()
                                .color(Color::white(0.95 * dim))
                                .vcenter()
                                .ellipsis(),
                        );
                        d2d.draw_text(
                            &opt.description,
                            Rect::new(tx, row_r.y + 22.0, tw, 15.0),
                            &TextStyle::default()
                                .size(9.8)
                                .color(Color::white(0.55 * dim))
                                .vcenter()
                                .ellipsis(),
                        );
                    } else {
                        d2d.draw_text(
                            &opt.label,
                            Rect::new(tx, row_r.y, tw, row_r.h),
                            &TextStyle::default()
                                .size(11.5)
                                .semibold()
                                .color(Color::white(0.95 * dim))
                                .vcenter()
                                .ellipsis(),
                        );
                    }

                    // Keyboard shortcut 1..6 (VK '1' = 0x31) — disabled while sending or app-only
                    if !options_locked {
                        let vk_num = 0x31u32 + idx as u32;
                        let key_picked = input
                            .keys
                            .iter()
                            .any(|k| k.vk == vk_num && !k.ctrl && !k.alt);
                        if oh.clicked || key_picked {
                            chosen = Some((idx, opt.id.clone(), opt.label.clone()));
                        }
                    }
                    opt_y += row_h + 6.0;
                }

                if let Some((oidx, oid, olbl)) = chosen {
                    if req.mirror_mode {
                        let active = svc.pipe.answer_mirror_option(
                            &svc.rt,
                            svc.ui.clone(),
                            &req.id,
                            &oid,
                            &olbl,
                            oidx + 1,
                        );
                        if !active {
                            // Late click after card finished elsewhere: close silently without acting.
                            act.dismiss = true;
                        }
                    } else {
                        if !svc.approval.respond(&req.id, "allow") {
                            svc.pipe.respond_option(&req.id, &oid, &olbl);
                        }
                        act.dismiss = true;
                    }
                }
            } else {
                // ---- CLASSIC BINARY ALLOW / DENY APPROVAL CARD ----
                let comp_r = Rect::new(notch_rect.x + pad_x, top_y, 44.0, 44.0);
                comp_state.mood = CompanionMood::Think;
                let appr_comp_clicked = comp_renderer.draw(
                    d2d,
                    hits,
                    "appr_comp",
                    comp_r,
                    44.0,
                    &settings.avatar,
                    settings.accent_hex(),
                    custom_photo,
                    comp_state,
                    input,
                );
                CompanionRenderer::cycle_avatar_on_click(
                    appr_comp_clicked,
                    settings,
                    custom_photo,
                    &svc.store,
                    &svc.ui,
                );

                let btn_w = 70.0;
                let btn_h = 26.0;
                let btn_x = notch_rect.right() - pad_x - btn_w;

                let deny_r = Rect::new(btn_x, top_y + 2.0, btn_w, btn_h);
                let dh = hits.register("appr_deny", deny_r, CursorKind::Pointer, None, input);
                if dh.hovered {
                    d2d.fill_rounded_rect(deny_r, 13.0, Color::white(0.08));
                }
                d2d.stroke_rounded_rect(
                    deny_r,
                    13.0,
                    1.0,
                    Color::white(if dh.hovered { 0.36 } else { 0.20 }),
                );
                d2d.draw_text(
                    "Deny",
                    deny_r,
                    &TextStyle::default()
                        .size(11.0)
                        .semibold()
                        .color(Color::white(0.88))
                        .center()
                        .vcenter()
                        .nowrap(),
                );
                if dh.clicked {
                    if !svc.approval.respond(&req.id, "deny") {
                        svc.pipe.respond(&req.id, "deny");
                    }
                    act.dismiss = true;
                }

                let allow_r = Rect::new(btn_x, deny_r.bottom() + 6.0, btn_w, btn_h);
                let ah = hits.register("appr_allow", allow_r, CursorKind::Pointer, None, input);
                d2d.fill_rounded_rect(
                    allow_r,
                    13.0,
                    Color::white(if ah.hovered { 0.88 } else { 1.0 }),
                );
                d2d.draw_text(
                    "Allow",
                    allow_r,
                    &TextStyle::default()
                        .size(11.0)
                        .semibold()
                        .color(Color::rgb(0, 0, 0))
                        .center()
                        .vcenter()
                        .nowrap(),
                );
                let enter_hit = input
                    .keys
                    .iter()
                    .any(|k| k.vk == crate::ui::widgets::VK_RETURN && !k.ctrl && !k.alt);
                if ah.clicked || enter_hit {
                    if !svc.approval.respond(&req.id, "allow") {
                        svc.pipe.respond(&req.id, "allow");
                    }
                    act.dismiss = true;
                } else if esc_pressed {
                    if !svc.approval.respond(&req.id, "deny") {
                        svc.pipe.respond(&req.id, "dismiss");
                    }
                    act.dismiss = true;
                }

                let mid_x = comp_r.right() + 10.0;
                let mid_w = (btn_x - mid_x - 10.0).max(120.0);
                let req_lbl_st = TextStyle::default()
                    .size(8.8)
                    .bold()
                    .color(Color::white(0.48))
                    .vcenter()
                    .nowrap();
                let (rlw, _) = d2d.measure_text("APPROVAL REQUEST", mid_w, &req_lbl_st);
                let rlw = rlw.ceil().min(mid_w - 44.0).max(60.0);
                d2d.draw_text(
                    "APPROVAL REQUEST",
                    Rect::new(mid_x, top_y, rlw + 2.0, 14.0),
                    &req_lbl_st,
                );
                let badge_x = mid_x + rlw + 8.0;
                let avail_bw = (mid_x + mid_w - badge_x).max(36.0);
                let badge_st = TextStyle::default().size(8.5).bold();
                let (btw, _) = d2d.measure_text(&badge_lbl, avail_bw, &badge_st);
                let bw = (btw + 10.0).min(avail_bw).max(36.0);
                let badge_r = Rect::new(badge_x, top_y, bw, 14.0);
                d2d.fill_rounded_rect(badge_r, 4.0, badge_col.with_alpha(0.18));
                d2d.stroke_rounded_rect(badge_r, 4.0, 1.0, badge_col.with_alpha(0.48));
                d2d.draw_text(
                    &badge_lbl,
                    badge_r,
                    &TextStyle::default()
                        .size(8.5)
                        .bold()
                        .color(badge_col)
                        .center()
                        .vcenter()
                        .ellipsis(),
                );
                let title_txt = if req.title.is_empty() {
                    "Approval request"
                } else {
                    req.title.as_str()
                };
                d2d.draw_text(
                    title_txt,
                    Rect::new(mid_x, top_y + 15.0, mid_w, 18.0),
                    &TextStyle::default()
                        .size(13.0)
                        .semibold()
                        .color(Color::white(1.0))
                        .vcenter()
                        .ellipsis(),
                );
                if !req.detail.trim().is_empty() {
                    let det_y = top_y + 35.0;
                    let det_h = (notch_rect.bottom() - 12.0 - det_y).max(18.0);
                    let det_r = Rect::new(mid_x, det_y, mid_w, det_h);
                    d2d.draw_text(
                        &req.detail,
                        det_r,
                        &TextStyle::default()
                            .size(11.0)
                            .line_height(15.0)
                            .color(Color::white(0.55))
                            .ellipsis(),
                    );
                }
            }
        }

        PopupState::Capture {
            path,
            renaming,
            flash_start_ms,
            status_msg,
            ..
        } => {
            let thumb_r = Rect::new(area.x, area.y + 12.0, 96.0, 96.0);
            d2d.draw_image(path, thumb_r, 14.0, 1.0, true);
            d2d.stroke_rounded_rect(thumb_r, 14.0, 1.0, Color::white(0.16));

            // Initial white camera shutter flash (0..320ms)
            let elapsed = input.now_ms.saturating_sub(*flash_start_ms);
            if elapsed < 320 {
                let a = 1.0 - (elapsed as f32 / 320.0);
                d2d.fill_rounded_rect(thumb_r, 14.0, Color::white(a * 0.85));
            }

            let rx = thumb_r.right() + 14.0;
            let rw = area.right() - rx;

            let fname = std::path::Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Screenshot");

            if *renaming {
                let ia = state.rename_input.draw(
                    d2d,
                    hits,
                    "cap_rename_inp",
                    Rect::new(rx, area.y + 8.0, rw - 28.0, 26.0),
                    "Nama file baru...",
                    false,
                    None,
                    input,
                );
                if ia.submitted {
                    if let Ok(new_path) = screenshot::rename_screenshot(path, &state.rename_input.text) {
                        let old_path = path.clone();
                        *path = new_path.clone();
                        *status_msg = "Nama diubah".to_string();
                        act.renamed_screenshot = Some((old_path, new_path));
                    }
                    *renaming = false;
                } else if ia.escaped {
                    *renaming = false;
                }
            } else {
                d2d.draw_text(
                    fname,
                    Rect::new(rx, area.y + 8.0, rw - 54.0, 22.0),
                    &TextStyle::default()
                        .size(12.5)
                        .semibold()
                        .color(Color::white(0.94))
                        .vcenter()
                        .ellipsis(),
                );
                if draw_icon_btn(
                    d2d,
                    hits,
                    "cap_edit_name",
                    Rect::new(area.right() - 52.0, area.y + 8.0, 22.0, 22.0),
                    IconId::Edit,
                    12.0,
                    Color::white(0.55),
                    Color::white(0.10),
                    Some("Ubah nama"),
                    input,
                ) {
                    let stem = std::path::Path::new(path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Screenshot");
                    state.rename_input.set_text(stem);
                    *renaming = true;
                }
            }

            if draw_icon_btn(
                d2d,
                hits,
                "cap_close",
                Rect::new(area.right() - 24.0, area.y + 8.0, 22.0, 22.0),
                IconId::Close,
                12.5,
                Color::white(0.55),
                Color::white(0.10),
                Some("Close"),
                input,
            ) {
                act.dismiss = true;
                return act;
            }

            let sub = if status_msg.is_empty() {
                "New screenshot captured"
            } else {
                status_msg.as_str()
            };
            d2d.draw_text(
                sub,
                Rect::new(rx, area.y + 34.0, rw, 18.0),
                &TextStyle::default().size(10.5).color(Color::white(0.55)).ellipsis(),
            );

            let by = area.bottom() - 34.0;
            if draw_pill_btn(
                d2d,
                hits,
                "cap_open",
                Rect::new(rx, by, 54.0, 25.0),
                "Open",
                false,
                None,
                input,
            ) {
                system::open_path_async(path);
                act.dismiss = true;
            }
            if draw_pill_btn(
                d2d,
                hits,
                "cap_reveal",
                Rect::new(rx + 60.0, by, 60.0, 25.0),
                "Folder",
                false,
                None,
                input,
            ) {
                system::reveal_path_async(path);
            }
            if draw_pill_btn(
                d2d,
                hits,
                "cap_ocr",
                Rect::new(rx + 126.0, by, 84.0, 25.0),
                "Copy Text",
                false,
                None,
                input,
            ) {
                let p_clone = path.clone();
                let ui = svc.ui.clone();
                if let Some(ocr_eng) = svc.ocr.clone() {
                    std::thread::spawn(move || {
                        match ocr_eng.recognize_file(&p_clone) {
                            Ok(text) => {
                                let trimmed = text.trim();
                                if trimmed.is_empty() {
                                    ui.send(UiEvent::CaptureStatus(
                                        "No text detected".to_string(),
                                    ));
                                } else if clipboard::copy_text(trimmed) {
                                    ui.send(UiEvent::CaptureStatus(
                                        "Text copied to clipboard ✓".to_string(),
                                    ));
                                } else {
                                    ui.send(UiEvent::CaptureStatus(
                                        "Failed to copy text".to_string(),
                                    ));
                                }
                            }
                            Err(_) => {
                                ui.send(UiEvent::CaptureStatus(
                                    "Failed to read image text".to_string(),
                                ));
                            }
                        }
                    });
                    *status_msg = "Extracting OCR text...".to_string();
                } else {
                    let _ = ocr::WinRtOcr::new();
                    *status_msg = "OCR unavailable".to_string();
                }
            }
            if draw_pill_btn(
                d2d,
                hits,
                "cap_ask_ai",
                Rect::new(rx + 216.0, by, 80.0, 25.0),
                "Ask AI",
                true,
                Some(accent),
                input,
            ) {
                act.ask_ai_image_path = Some(path.clone());
                act.dismiss = true;
            }
            if draw_icon_btn(
                d2d,
                hits,
                "cap_trash",
                Rect::new(area.right() - 26.0, by, 25.0, 25.0),
                IconId::Trash,
                13.0,
                Color::rgb(239, 68, 68),
                Color::rgba(239, 68, 68, 0.22),
                Some("Delete screenshot"),
                input,
            ) {
                let _ = screenshot::discard_screenshot(path);
                act.deleted_screenshot_path = Some(path.clone());
                act.dismiss = true;
            }
        }

        PopupState::Reminder {
            message,
            at_ms,
            start_ms,
            ..
        } => {
            let t = input.now_ms.saturating_sub(*start_ms) as f32 / 1000.0;
            let comp_r = Rect::new(area.x + 6.0, area.center_y() - 32.0, 62.0, 64.0);
            for i in 0..3 {
                let ph = (t * 0.62 + i as f32 * 0.33).fract();
                let rad = 22.0 + ph * 17.0;
                d2d.stroke_circle(
                    comp_r.center_x(),
                    comp_r.center_y(),
                    rad,
                    1.1,
                    Color::white((1.0 - ph) * 0.22),
                );
            }
            comp_state.mood = CompanionMood::Hop;
            let rc = comp_renderer.draw(
                d2d,
                hits,
                "rem_comp",
                comp_r,
                54.0,
                &settings.avatar,
                settings.accent_hex(),
                custom_photo,
                comp_state,
                input,
            );
            CompanionRenderer::cycle_avatar_on_click(
                rc,
                settings,
                custom_photo,
                &svc.store,
                &svc.ui,
            );

            // Pastel accent bell badge at top-right of mascot matching Foto 3
            let swing = (t * 7.5).sin() * 1.5;
            let badge_cx = comp_r.right() - 7.0 + swing;
            let badge_cy = comp_r.y + 10.0;
            d2d.fill_circle(badge_cx, badge_cy, 11.5, accent);
            d2d.draw_icon(
                IconId::Bell,
                Rect::new(badge_cx - 6.0, badge_cy - 6.0, 12.0, 12.0),
                Color::rgb(12, 12, 16),
                2.2,
                1.0,
            );

            let tx = comp_r.right() + 14.0;
            let tw = (area.right() - tx).max(120.0);
            let time_label = {
                use chrono::Local;
                let is_24h = settings.is_24h();
                let from_at = if *at_ms > 0 {
                    crate::state::format_epoch_time(*at_ms, is_24h)
                } else {
                    String::new()
                };
                if from_at.is_empty() {
                    crate::state::format_time_local(&Local::now(), is_24h)
                } else {
                    from_at
                }
            };
            d2d.draw_text(
                &format!("REMINDER · {}", time_label),
                Rect::new(tx, area.y + 4.0, tw, 14.0),
                &TextStyle::default()
                    .size(10.0)
                    .bold()
                    .color(accent),
            );
            let msg_r = Rect::new(tx, area.y + 21.0, tw, 40.0);
            d2d.push_clip_rect(msg_r);
            d2d.draw_text(
                if message.trim().is_empty() { "It's time" } else { message },
                msg_r,
                &TextStyle::default()
                    .size(15.0)
                    .semibold()
                    .color(Color::white(0.96))
                    .line_height(18.5)
                    .ellipsis(),
            );
            d2d.pop_clip_rect();

            let by = area.bottom() - 28.0;
            let ok_r = Rect::new(tx, by, 76.0, 26.0);
            let ok_h = hits.register("rem_ok", ok_r, CursorKind::Pointer, None, input);
            d2d.fill_rounded_rect(ok_r, 13.0, accent.with_alpha(if ok_h.hovered { 1.0 } else { 0.94 }));
            d2d.draw_text(
                "Got it",
                ok_r,
                &TextStyle::default()
                    .size(11.0)
                    .semibold()
                    .color(Color::rgb(12, 12, 16))
                    .center()
                    .vcenter(),
            );
            if ok_h.clicked {
                act.dismiss = true;
            }
            if draw_pill_btn(
                d2d,
                hits,
                "rem_snooze",
                Rect::new(ok_r.right() + 7.0, by, 96.0, 26.0),
                "Snooze 5 min",
                false,
                None,
                input,
            ) {
                let mut rems: Vec<ReminderItem> =
                    serde_json::from_value(svc.store.get("reminders")).unwrap_or_default();
                rems.push(ReminderItem {
                    id: format!("snz{}", now_unix_ms()),
                    at: now_unix_ms() + 300_000,
                    message: message.clone(),
                });
                if let Ok(v) = serde_json::to_value(rems) {
                    svc.store.set(Some(&svc.ui), "reminders", v);
                }
                act.dismiss = true;
            }
        }

        PopupState::AgentCalendarAlert {
            event_id: _,
            title,
            time_label,
            minutes_before,
            note,
            meeting_link,
            start_ms,
            ..
        } => {
            let agent_cyan = Color::rgb(56, 189, 248);
            let t = input.now_ms.saturating_sub(*start_ms) as f32 / 1000.0;
            let comp_r = Rect::new(area.x + 4.0, area.center_y() - 24.0, 48.0, 48.0);
            let glow_a = 0.14 + 0.08 * (t * 2.6).sin().abs();
            d2d.fill_circle(
                comp_r.center_x(),
                comp_r.center_y(),
                26.0,
                agent_cyan.with_alpha(glow_a),
            );
            comp_state.mood = CompanionMood::Speaking;
            let ac = comp_renderer.draw(
                d2d,
                hits,
                "agent_cal_comp",
                comp_r,
                44.0,
                &settings.avatar,
                settings.accent_hex(),
                custom_photo,
                comp_state,
                input,
            );
            CompanionRenderer::cycle_avatar_on_click(
                ac,
                settings,
                custom_photo,
                &svc.store,
                &svc.ui,
            );

            // Sparkle badge at bottom-right of mascot (distinct from Reminder's bell/sonar)
            let bx = comp_r.right() - 6.0;
            let by_b = comp_r.bottom() - 8.0;
            d2d.fill_circle(bx, by_b, 9.5, agent_cyan);
            d2d.draw_icon(
                IconId::Sparkles,
                Rect::new(bx - 5.2, by_b - 5.2, 10.4, 10.4),
                Color::rgb(10, 12, 16),
                2.0,
                1.0,
            );

            let tx = comp_r.right() + 14.0;
            let priv_pad = if privacy.mic || privacy.camera { 24.0 } else { 0.0 };
            let row_right = area.right() - priv_pad;

            let time_chip_txt = if time_label.trim().is_empty() {
                "Segera".to_string()
            } else {
                time_label.trim().to_string()
            };
            let chip_st = TextStyle::default()
                .size(10.0)
                .medium()
                .color(Color::white(0.84))
                .vcenter()
                .nowrap();
            let (ctw, _) = d2d.measure_text(&time_chip_txt, 90.0, &chip_st);
            let chip_w = (ctw + 26.0).clamp(58.0, 102.0);
            let chip_r = Rect::new(row_right - chip_w, area.y + 1.0, chip_w, 18.0);
            d2d.fill_rounded_rect(chip_r, 9.0, Color::white(0.08));
            d2d.stroke_rounded_rect(chip_r, 9.0, 1.0, Color::white(0.12));
            d2d.draw_icon(
                IconId::Calendar,
                Rect::new(chip_r.x + 7.0, chip_r.center_y() - 5.0, 10.0, 10.0),
                agent_cyan,
                1.9,
                1.0,
            );
            d2d.draw_text(
                &time_chip_txt,
                Rect::new(chip_r.x + 19.0, chip_r.y, chip_r.w - 23.0, chip_r.h),
                &chip_st,
            );

            d2d.draw_icon(
                IconId::Sparkles,
                Rect::new(tx, area.y + 4.0, 11.0, 11.0),
                agent_cyan,
                2.0,
                1.0,
            );
            let meta_w = (chip_r.x - (tx + 15.0) - 8.0).max(80.0);
            d2d.draw_text(
                &format!("AGENT · IN {} MIN", minutes_before),
                Rect::new(tx + 15.0, area.y + 2.0, meta_w, 15.0),
                &TextStyle::default()
                    .size(10.0)
                    .bold()
                    .color(agent_cyan)
                    .vcenter()
                    .ellipsis(),
            );

            let tw = (area.right() - tx).max(140.0);
            let title_disp = if title.trim().is_empty() {
                "Calendar Event".to_string()
            } else {
                title.trim().to_string()
            };
            d2d.draw_text(
                &title_disp,
                Rect::new(tx, area.y + 21.0, tw, 20.0),
                &TextStyle::default()
                    .size(14.0)
                    .semibold()
                    .color(Color::white(0.96))
                    .vcenter()
                    .ellipsis(),
            );

            let note_clean = if let Some(lk) = meeting_link {
                note.replace(&lk.url, "")
            } else {
                note.clone()
            };
            let note_trim = note_clean.trim();
            let sub_txt = if !note_trim.is_empty() {
                format!("At {} · {}", time_chip_txt, note_trim)
            } else {
                format!(
                    "Your calendar event starts in {} minutes ({}).",
                    minutes_before, time_chip_txt
                )
            };
            d2d.draw_text(
                &sub_txt,
                Rect::new(tx, area.y + 42.0, tw, 17.0),
                &TextStyle::default()
                    .size(11.0)
                    .color(Color::white(0.64))
                    .vcenter()
                    .ellipsis(),
            );

            let by = area.bottom() - 25.0;
            if let Some(lk) = meeting_link.clone() {
                let oke_r = Rect::new(area.right() - 54.0, by, 54.0, 24.0);
                if draw_pill_btn(d2d, hits, "agent_cal_ok", oke_r, "Oke", false, None, input) {
                    act.dismiss = true;
                }
                let cal_r = Rect::new(oke_r.x - 80.0, by, 74.0, 24.0);
                if draw_pill_btn(
                    d2d,
                    hits,
                    "agent_cal_open",
                    cal_r,
                    "Calendar",
                    false,
                    None,
                    input,
                ) {
                    act.open_calendar = true;
                    act.dismiss = true;
                }
                let join_r = Rect::new(cal_r.x - 64.0, by, 58.0, 24.0);
                if draw_pill_btn(
                    d2d,
                    hits,
                    "agent_cal_join",
                    join_r,
                    "Join",
                    true,
                    Some(Color::rgb(37, 99, 235)),
                    input,
                ) {
                    svc.rt.spawn(async move {
                        let _ = system::join_meeting_smart(lk).await;
                    });
                    act.dismiss = true;
                }
            } else {
                let ok_r = Rect::new(area.right() - 82.0, by, 82.0, 24.0);
                let ok_h = hits.register("agent_cal_ok", ok_r, CursorKind::Pointer, None, input);
                d2d.fill_rounded_rect(
                    ok_r,
                    12.0,
                    agent_cyan.with_alpha(if ok_h.hovered { 1.0 } else { 0.92 }),
                );
                d2d.draw_text(
                    "Mengerti",
                    ok_r,
                    &TextStyle::default()
                        .size(11.0)
                        .semibold()
                        .color(Color::rgb(12, 12, 16))
                        .center()
                        .vcenter(),
                );
                if ok_h.clicked {
                    act.dismiss = true;
                }
                let cal_r = Rect::new(ok_r.x - 110.0, by, 102.0, 24.0);
                if draw_pill_btn(
                    d2d,
                    hits,
                    "agent_cal_open",
                    cal_r,
                    "Lihat Calendar",
                    false,
                    None,
                    input,
                ) {
                    act.open_calendar = true;
                    act.dismiss = true;
                }
            }
        }

        PopupState::Notif {
            payload,
            replying,
            ..
        } => {
            let av_r = Rect::new(area.x + 2.0, area.y + 2.0, 36.0, 36.0);
            let logo_path = crate::backend::notif::normalize_logo_path(&payload.logo);
            if !logo_path.is_empty() && std::path::Path::new(&logo_path).exists() {
                d2d.draw_image(&logo_path, av_r, 18.0, 1.0, true);
            } else {
                d2d.fill_circle(av_r.center_x(), av_r.center_y(), 18.0, accent.with_alpha(0.22));
                let ini = if payload.app.to_lowercase().contains("zapfast") {
                    "Z".to_string()
                } else {
                    payload
                        .app
                        .chars()
                        .next()
                        .unwrap_or('N')
                        .to_uppercase()
                        .to_string()
                };
                d2d.draw_text(
                    &ini,
                    av_r,
                    &TextStyle::default()
                        .size(14.5)
                        .bold()
                        .color(accent)
                        .center()
                        .vcenter(),
                );
            }
            if payload.is_call {
                let dx = av_r.right() - 4.0;
                let dy = av_r.bottom() - 4.0;
                d2d.fill_circle(dx, dy, 6.0, Color::rgb(11, 11, 13));
                d2d.fill_circle(dx, dy, 4.5, Color::rgb(34, 197, 94));
            }

            let tx = av_r.right() + 12.0;
            let tw = (area.right() - tx).max(140.0);
            let title_s = if payload.title.is_empty() {
                &payload.app
            } else {
                &payload.title
            };
            d2d.draw_text(
                title_s,
                Rect::new(tx, area.y + 2.0, (tw - 20.0).max(80.0), 19.0),
                &TextStyle::default()
                    .size(12.5)
                    .semibold()
                    .color(Color::white(0.95))
                    .ellipsis(),
            );
            let mut body_fallback = String::new();
            let body_s = notif_effective_body(payload, &mut body_fallback);
            let btn_top = if *replying {
                area.bottom() - 28.0
            } else {
                area.bottom() - 24.0
            };
            let body_avail_h = (btn_top - 8.0 - (area.y + 23.0)).max(15.5);
            let body_r = Rect::new(tx, area.y + 23.0, tw, body_avail_h);
            d2d.push_clip_rect(body_r);
            d2d.draw_text(
                body_s,
                body_r,
                &TextStyle::default()
                    .size(11.0)
                    .color(if payload.is_call {
                        Color::rgb(134, 239, 172)
                    } else {
                        Color::white(0.74)
                    })
                    .line_height(15.5)
                    .ellipsis(),
            );
            d2d.pop_clip_rect();

            let primary_lbl = notif_primary_action_label(
                &payload.app,
                &payload.site,
                &payload.title,
                &payload.body,
                !payload.inputs.is_empty(),
            );

            if *replying {
                let cap_y = area.bottom() - 28.0;
                let inp_r = Rect::new(tx, cap_y, (tw - 68.0).max(100.0), 28.0);
                let ph = payload
                    .inputs
                    .first()
                    .map(|i| i.placeholder.as_str())
                    .filter(|p| !p.is_empty())
                    .unwrap_or("Write a quick reply...");
                let ra = state.notif_reply_input.draw_styled(
                    d2d,
                    hits,
                    "notif_reply_inp",
                    inp_r,
                    ph,
                    false,
                    Some(
                        TextStyle::default()
                            .size(11.5)
                            .color(Color::white(0.92))
                            .vcenter()
                            .nowrap(),
                    ),
                    &TextInputStyle::capsule(28.0),
                    input,
                );
                let send_hit = draw_pill_btn(
                    d2d,
                    hits,
                    "notif_reply_send",
                    Rect::new(inp_r.right() + 6.0, cap_y + 1.0, 62.0, 26.0),
                    "Send",
                    true,
                    Some(Color::rgb(52, 211, 153)),
                    input,
                );
                if ra.escaped {
                    *replying = false;
                    state.notif_reply_input.clear();
                } else if (ra.submitted || send_hit) && !state.notif_reply_input.text.trim().is_empty()
                {
                    let reply_txt = state.notif_reply_input.text.trim().to_string();
                    let raw_a = if payload.raw_app.trim().is_empty() {
                        payload.app.clone()
                    } else {
                        payload.raw_app.clone()
                    };
                    let act_args = payload
                        .actions
                        .iter()
                        .find(|a| !a.input_id.is_empty())
                        .map(|a| a.args.clone())
                        .unwrap_or_else(|| payload.launch.clone());
                    let inp_id = payload
                        .inputs
                        .first()
                        .map(|i| i.id.clone())
                        .unwrap_or_default();
                    let u = crate::backend::notif::target_url_of(
                        &payload.launch,
                        &payload.jid,
                        &payload.site,
                    );
                    let p = crate::backend::notif::parse_profile(&payload.launch);
                    let s = payload.title.clone();
                    let self_hwnd = svc.ui.get_hwnd();
                    let ui_tx = svc.ui.clone();
                    let body_txt = payload.body.clone();
                    svc.rt.spawn(async move {
                        if system::notif_send_reply(&raw_a, &act_args, &inp_id, &reply_txt).await {
                            return;
                        }
                        // Zen/Firefox toasts carry no reply input, so native
                        // quick reply cannot work. Open the sender chat and
                        // paste the draft there — never press Enter.
                        let opened = system::notif_open_rich(&raw_a, &act_args, &u, &p, &s).await;
                        let routed = opened.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                        if !routed {
                            return;
                        }
                        let txt = reply_txt.clone();
                        let pasted = tokio::task::spawn_blocking(move || {
                            std::thread::sleep(std::time::Duration::from_millis(1500));
                            crate::backend::win::paste_text(&txt, self_hwnd).is_ok()
                        })
                        .await
                        .unwrap_or(false);
                        let msg = if pasted {
                            "Reply pasted in chat — review and send manually."
                        } else {
                            "Chat opened. Auto-reply failed — type your message in chat."
                        };
                        ui_tx.send(crate::events::UiEvent::ConvoAiDoneNotification {
                            title: "WhatsApp Reply".to_string(),
                            body: msg.to_string(),
                        });
                        let _ = body_txt;
                    });
                    state.notif_reply_input.clear();
                    *replying = false;
                    act.dismiss = true;
                }
            } else if payload.is_call {
                let by = area.bottom() - 24.0;
                let mut rx = area.right();
                rx -= 68.0;
                if draw_pill_btn(
                    d2d,
                    hits,
                    "notif_call_open",
                    Rect::new(rx, by, 68.0, 24.0),
                    "Open",
                    true,
                    Some(Color::rgb(34, 197, 94)),
                    input,
                ) {
                    let p_clone = payload.clone();
                    svc.rt.spawn(async move {
                        system::focus_call_window_no_uia(p_clone).await;
                    });
                    act.dismiss = true;
                }
                rx -= 66.0;
                if draw_pill_btn(
                    d2d,
                    hits,
                    "notif_call_close",
                    Rect::new(rx, by, 60.0, 24.0),
                    "Close",
                    false,
                    None,
                    input,
                ) {
                    act.dismiss = true;
                }
            } else {
                let by = area.bottom() - 24.0;
                let mut rx = area.right();
                rx -= 58.0;
                if draw_pill_btn(
                    d2d,
                    hits,
                    "notif_pop_ok",
                    Rect::new(rx, by, 58.0, 24.0),
                    "OK",
                    true,
                    Some(accent),
                    input,
                ) {
                    act.dismiss = true;
                }
                rx -= 78.0;
                if draw_pill_btn(
                    d2d,
                    hits,
                    "notif_pop_open",
                    Rect::new(rx, by, 72.0, 24.0),
                    primary_lbl,
                    false,
                    None,
                    input,
                ) {
                    if primary_lbl == "Reply" && !payload.inputs.is_empty() {
                        *replying = true;
                        state.notif_reply_input.clear();
                        hits.focused_input = Some("input:notif_reply_inp".to_string());
                        // Remember the chat window NOW, before the notch takes
                        // focus for typing, so a failed native reply can still
                        // paste into the right window later.
                        crate::backend::win::capture_paste_target(svc.ui.get_hwnd());
                    } else if let Some(ev) =
                        crate::backend::notif::internal_link_event(&payload.launch)
                    {
                        svc.ui.send(ev);
                        act.dismiss = true;
                    } else {
                        let h = if payload.raw_app.trim().is_empty() {
                            payload.app.clone()
                        } else {
                            payload.raw_app.clone()
                        };
                        let u = crate::backend::notif::target_url_of(
                            &payload.launch,
                            &payload.jid,
                            &payload.site,
                        );
                        let p = crate::backend::notif::parse_profile(&payload.launch);
                        let ln = payload.launch.clone();
                        let s = payload.title.clone();
                        svc.rt.spawn(async move {
                            system::notif_open_rich(&h, &ln, &u, &p, &s).await;
                        });
                        act.dismiss = true;
                    }
                }
                if let Some(otp) = extract_otp_code(&payload.body) {
                    let lbl = format!("Copy {}", otp);
                    let w_otp = (lbl.len() as f32 * 6.5 + 18.0).clamp(74.0, 118.0);
                    rx -= w_otp + 6.0;
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "notif_pop_otp",
                        Rect::new(rx, by, w_otp, 24.0),
                        &lbl,
                        false,
                        Some(Color::rgb(52, 211, 153)),
                        input,
                    ) {
                        clipboard::copy_text(&otp);
                        act.dismiss = true;
                    }
                }
            }
        }

        PopupState::Meeting {
            title,
            subtitle,
            link,
            ..
        } => {
            let m_area = notch_rect.inset(14.0, 12.0);
            let badge = Rect::new(m_area.x, m_area.center_y() - 17.0, 34.0, 34.0);
            d2d.fill_rounded_rect(badge, 10.0, Color::rgb(37, 99, 235));
            d2d.draw_icon(
                IconId::Video,
                Rect::new(badge.center_x() - 8.5, badge.center_y() - 8.5, 17.0, 17.0),
                Color::white(0.98),
                1.8,
                1.0,
            );

            let close_r = Rect::new(m_area.right() - 20.0, m_area.center_y() - 10.0, 20.0, 20.0);
            if draw_icon_btn(
                d2d,
                hits,
                "meet_close",
                close_r,
                IconId::Close,
                11.0,
                Color::white(0.45),
                Color::white(0.10),
                Some("Close"),
                input,
            ) {
                act.dismiss = true;
                return act;
            }

            let join_r = Rect::new(close_r.x - 62.0, m_area.center_y() - 14.0, 56.0, 28.0);
            let jh = hits.register(
                "meet_join_btn",
                join_r,
                CursorKind::Pointer,
                Some(format!("Join via {}", link.provider.label())),
                input,
            );
            d2d.fill_rounded_rect(
                join_r,
                11.0,
                if jh.hovered {
                    Color::rgb(59, 130, 246)
                } else {
                    Color::rgb(37, 99, 235)
                },
            );
            d2d.draw_text(
                "Join",
                join_r,
                &TextStyle::default()
                    .size(11.5)
                    .bold()
                    .color(Color::white(0.98))
                    .center()
                    .vcenter(),
            );
            if jh.clicked {
                let lk = link.clone();
                svc.rt.spawn(async move {
                    let _ = system::join_meeting_smart(lk).await;
                });
                act.dismiss = true;
            }

            let tx = badge.right() + 10.0;
            let tw = (join_r.x - tx - 8.0).max(80.0);
            d2d.draw_text(
                title,
                Rect::new(tx, m_area.center_y() - 16.0, tw, 17.0),
                &TextStyle::default()
                    .size(12.5)
                    .semibold()
                    .color(Color::white(0.96))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                subtitle,
                Rect::new(tx, m_area.center_y() + 1.0, tw, 15.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(Color::white(0.56))
                    .vcenter()
                    .ellipsis(),
            );
        }

        PopupState::Offline { .. } => {
            let o_area = notch_rect.inset(14.0, 12.0);
            let badge = Rect::new(o_area.x, o_area.center_y() - 17.0, 34.0, 34.0);
            d2d.fill_rounded_rect(badge, 17.0, Color::rgb(127, 29, 29));
            d2d.draw_icon(
                IconId::Wifi,
                Rect::new(badge.center_x() - 8.5, badge.center_y() - 8.5, 17.0, 17.0),
                Color::rgb(248, 113, 113),
                1.8,
                1.0,
            );
            // Diagonal slash over the wifi glyph = offline.
            d2d.draw_line(
                badge.x + 8.0,
                badge.bottom() - 8.0,
                badge.right() - 8.0,
                badge.y + 8.0,
                2.0,
                Color::rgb(248, 113, 113),
            );

            let close_r = Rect::new(o_area.right() - 20.0, o_area.center_y() - 10.0, 20.0, 20.0);
            if draw_icon_btn(
                d2d,
                hits,
                "offline_close",
                close_r,
                IconId::Close,
                11.0,
                Color::white(0.45),
                Color::white(0.10),
                Some("Close"),
                input,
            ) {
                act.dismiss = true;
                return act;
            }

            let tx = badge.right() + 10.0;
            let tw = (close_r.x - tx - 8.0).max(80.0);
            d2d.draw_text(
                "Offline",
                Rect::new(tx, o_area.center_y() - 16.0, tw, 17.0),
                &TextStyle::default()
                    .size(12.5)
                    .semibold()
                    .color(Color::white(0.96))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                "Koneksi internet terputus",
                Rect::new(tx, o_area.center_y() + 1.0, tw, 15.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(Color::white(0.56))
                    .vcenter()
                    .ellipsis(),
            );
        }

        PopupState::Welcome {
            started_at_ms,
            expires_at_ms,
        } => {
            use chrono::Timelike;
            let total_ms = expires_at_ms.saturating_sub(*started_at_ms).max(1200) as f32;
            let elapsed = input.now_ms.saturating_sub(*started_at_ms) as f32;
            let p = (elapsed / total_ms).clamp(0.0, 1.0);
            let fade_in = (elapsed / 320.0).clamp(0.0, 1.0);
            let fade_out = ((total_ms - elapsed) / 420.0).clamp(0.0, 1.0);
            let content_alpha = (fade_in * fade_out).clamp(0.0, 1.0);

            // Animated ambient background wash inside the Notch / Island shell (outer clip is
            // already applied by push_notch_clip, so never apply an inner rounded clip here!)
            let mascot_col = Color::from_hex(settings.accent_hex());
            d2d.fill_linear_rounded_rect(
                notch_rect,
                0.0,
                (notch_rect.x, notch_rect.center_y()),
                (notch_rect.right(), notch_rect.center_y()),
                &[
                    (0.0, mascot_col.with_alpha(0.14 * content_alpha)),
                    (0.45, mascot_col.with_alpha(0.06 * content_alpha)),
                    (1.0, mascot_col.with_alpha(0.01 * content_alpha)),
                ],
            );
            let sweep_x = notch_rect.x + 36.0 + (notch_rect.w - 72.0) * p;
            d2d.fill_radial_glow(
                sweep_x,
                notch_rect.center_y(),
                notch_rect.w * 0.44,
                notch_rect.h * 0.95,
                mascot_col.with_alpha(0.24 * content_alpha),
                mascot_col.with_alpha(0.0),
            );
            d2d.fill_radial_glow(
                notch_rect.x + 48.0,
                notch_rect.center_y(),
                74.0,
                52.0,
                mascot_col.with_alpha(0.18 * content_alpha),
                mascot_col.with_alpha(0.0),
            );

            // Click anywhere on the welcome banner or press Esc to dismiss early
            let wh = hits.register(
                "welcome_banner",
                notch_rect,
                CursorKind::Pointer,
                None,
                input,
            );
            if wh.clicked || esc_pressed {
                act.dismiss = true;
            }

            let w_area = notch_rect.inset(16.0, 10.0);
            let comp_r = Rect::new(w_area.x + 6.0, w_area.center_y() - 21.0, 42.0, 42.0);
            comp_state.mood = CompanionMood::Wave;
            let _ = comp_renderer.draw(
                d2d,
                hits,
                "welcome_comp",
                comp_r,
                40.0,
                &settings.avatar,
                settings.accent_hex(),
                custom_photo,
                comp_state,
                input,
            );

            let hour = chrono::Local::now().hour();
            let greeting = if settings.is_id() {
                match hour {
                    4..=10 => "Selamat pagi!",
                    11..=14 => "Selamat siang!",
                    15..=17 => "Selamat sore!",
                    _ => "Selamat malam!",
                }
            } else {
                match hour {
                    4..=11 => "Good morning!",
                    12..=17 => "Good afternoon!",
                    _ => "Good evening!",
                }
            };
            let subtitle = crate::state::tr(
                settings.is_id(),
                "SelaBar is ready to help",
                "SelaBar siap membantu hari ini",
            );

            // Leave clean breathing room on right of mascot so waving hand never collides with text
            let tx = comp_r.right() + 20.0;
            let tw = (w_area.right() - tx - 4.0).max(120.0);
            let slide_y = (1.0 - fade_in) * 5.0;
            d2d.draw_text(
                greeting,
                Rect::new(tx, w_area.center_y() - 17.0 + slide_y, tw, 19.0),
                &TextStyle::default()
                    .size(13.5)
                    .semibold()
                    .color(Color::white(0.96 * content_alpha))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                subtitle,
                Rect::new(tx, w_area.center_y() + 2.0 + slide_y, tw, 15.0),
                &TextStyle::default()
                    .size(10.8)
                    .color(Color::white(0.58 * content_alpha))
                    .vcenter()
                    .ellipsis(),
            );
        }

        PopupState::Done { duration_sec, .. } => {
            // Foto 3/4: centered mascot + seamless solid white speech bubble tail + pill
            let bub_w = 144.0;
            let top_w = 52.0 + 12.0 + bub_w;
            let top_x = area.center_x() - top_w * 0.5;
            let top_y = area.y + 4.0;
            let comp_r = Rect::new(top_x, top_y, 52.0, 52.0);
            comp_state.mood = CompanionMood::Hop;
            let done_clicked = comp_renderer.draw(
                d2d,
                hits,
                "done_comp",
                comp_r,
                46.0,
                &settings.avatar,
                settings.accent_hex(),
                custom_photo,
                comp_state,
                input,
            );
            CompanionRenderer::cycle_avatar_on_click(
                done_clicked,
                settings,
                custom_photo,
                &svc.store,
                &svc.ui,
            );

            let bub = Rect::new(comp_r.right() + 12.0, top_y + 3.0, bub_w, 46.0);
            let bub_col = Color::white(0.96);
            d2d.fill_triangle(
                (bub.x + 6.0, bub.center_y() - 6.0),
                (bub.x - 6.5, bub.center_y()),
                (bub.x + 6.0, bub.center_y() + 6.0),
                bub_col,
            );
            d2d.fill_rounded_rect(bub, 14.0, bub_col);
            d2d.draw_text(
                "All done!",
                Rect::new(bub.x + 14.0, bub.y + 7.0, bub.w - 28.0, 17.0),
                &TextStyle::default()
                    .size(13.0)
                    .bold()
                    .color(Color::rgb(12, 12, 16))
                    .vcenter(),
            );
            d2d.draw_text(
                "Focus complete",
                Rect::new(bub.x + 14.0, bub.y + 24.0, bub.w - 28.0, 14.0),
                &TextStyle::default()
                    .size(10.0)
                    .medium()
                    .color(Color::rgba(12, 12, 16, 0.52))
                    .vcenter(),
            );

            let dur_lbl = if *duration_sec < 60 {
                format!("{} sec", duration_sec)
            } else {
                format!("{} min", (*duration_sec + 30) / 60)
            };
            let dur_st = TextStyle::default().size(11.0).semibold().color(accent);
            let of_st = TextStyle::default().size(11.0).medium().color(Color::white(0.50));
            let (dur_w, _) = d2d.measure_text(&dur_lbl, 80.0, &dur_st);
            let (of_w, _) = d2d.measure_text(" of focus", 80.0, &of_st);
            let again_w = 68.0;
            let done_w = 68.0;
            let bot_w = dur_w + of_w + 12.0 + again_w + 6.0 + done_w;
            let mut bx = area.center_x() - bot_w * 0.5;
            let by = area.bottom() - 28.0;
            d2d.draw_text(&dur_lbl, Rect::new(bx, by, dur_w + 2.0, 26.0), &dur_st.vcenter());
            bx += dur_w;
            d2d.draw_text(" of focus", Rect::new(bx, by, of_w + 2.0, 26.0), &of_st.vcenter());
            bx += of_w + 12.0;

            let again_r = Rect::new(bx, by, again_w, 26.0);
            let again_h = hits.register("done_again", again_r, CursorKind::Pointer, None, input);
            d2d.fill_rounded_rect(again_r, 13.0, accent.with_alpha(if again_h.hovered { 1.0 } else { 0.94 }));
            d2d.draw_text(
                "Again",
                again_r,
                &TextStyle::default()
                    .size(11.0)
                    .semibold()
                    .color(Color::rgb(12, 12, 16))
                    .center()
                    .vcenter(),
            );
            if again_h.clicked {
                act.restart_focus = true;
                act.dismiss = true;
            }
            if draw_pill_btn(
                d2d,
                hits,
                "done_ok",
                Rect::new(again_r.right() + 6.0, by, done_w, 26.0),
                "Done",
                false,
                None,
                input,
            ) {
                act.dismiss = true;
            }
        }
    }

    if esc_pressed && !act.dismiss {
        match popup {
            PopupState::Approval { req, .. } => {
                if !svc.approval.respond(&req.id, "deny") {
                    svc.pipe.respond(&req.id, "deny");
                }
                act.dismiss = true;
            }
            PopupState::WhisperSetup { .. }
            | PopupState::UpdateAvailable { .. }
            | PopupState::AgentCalendarAlert { .. }
            | PopupState::Meeting { .. }
            | PopupState::Reminder { .. }
            | PopupState::Done { .. }
            | PopupState::Offline { .. }
            | PopupState::Notif { replying: false, .. } => {
                act.dismiss = true;
            }
            _ => {}
        }
    }

    let _ = (PI, approval_gate::play_done_chime);
    act
}

fn draw_translate_lang_pill(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id_prefix: &str,
    rect: Rect,
    label: &str,
    tooltip: &str,
    input: &UiInput,
) -> (isize, bool) {
    d2d.fill_rounded_rect(rect, rect.h * 0.5, Color::rgb(20, 20, 24));
    d2d.stroke_rounded_rect(rect, rect.h * 0.5, 1.0, Color::white(0.08));

    let prev_r = Rect::new(rect.x + 2.0, rect.y, 26.0, rect.h);
    let next_r = Rect::new(rect.right() - 28.0, rect.y, 26.0, rect.h);
    let mid_r = Rect::new(
        prev_r.right(),
        rect.y,
        (next_r.x - prev_r.right()).max(20.0),
        rect.h,
    );

    let hp = hits.register(
        format!("{}_prev", id_prefix),
        prev_r,
        CursorKind::Pointer,
        Some(tooltip.to_string()),
        input,
    );
    let hm = hits.register(
        format!("{}_mid", id_prefix),
        mid_r,
        CursorKind::Pointer,
        Some(tooltip.to_string()),
        input,
    );
    let hn = hits.register(
        format!("{}_next", id_prefix),
        next_r,
        CursorKind::Pointer,
        Some(tooltip.to_string()),
        input,
    );

    d2d.draw_icon(
        IconId::ChevronLeft,
        Rect::new(prev_r.center_x() - 6.0, prev_r.center_y() - 6.0, 12.0, 12.0),
        Color::white(if hp.hovered { 0.92 } else { 0.45 }),
        2.0,
        1.0,
    );
    d2d.draw_text(
        label,
        mid_r,
        &TextStyle::default()
            .size(12.0)
            .semibold()
            .color(Color::white(if hm.hovered { 0.98 } else { 0.90 }))
            .center()
            .vcenter()
            .nowrap()
            .ellipsis(),
    );
    d2d.draw_icon(
        IconId::ChevronRight,
        Rect::new(next_r.center_x() - 6.0, next_r.center_y() - 6.0, 12.0, 12.0),
        Color::white(if hn.hovered { 0.92 } else { 0.45 }),
        2.0,
        1.0,
    );

    let mut delta = 0isize;
    if hp.clicked || hm.right_clicked {
        delta = -1;
    } else if hn.clicked || hm.clicked {
        delta = 1;
    } else if rect.contains(input.mouse_x, input.mouse_y) && input.wheel_y.abs() > 0.01 {
        delta = if input.wheel_y > 0.0 { -1 } else { 1 };
    }
    let interacted = hp.clicked || hm.clicked || hm.right_clicked || hn.clicked;
    (delta, interacted)
}

pub fn approval_provider_badge(req: &ApprovalRequest, is_internal: bool) -> (String, Color) {
    let src_low = req.source.trim().to_lowercase();
    let tool_low = req.tool.trim().to_lowercase();
    let haystack = if !src_low.is_empty() {
        format!("{} {}", src_low, tool_low)
    } else {
        tool_low
    };
    if haystack.contains("antigravity") || haystack.contains("agy") {
        return ("ANTIGRAVITY".to_string(), Color::rgb(56, 189, 248));
    }
    if haystack.contains("opencode") {
        return ("OPENCODE".to_string(), Color::rgb(96, 165, 250));
    }
    if haystack.contains("zcode") {
        return ("ZCODE".to_string(), Color::rgb(192, 132, 252));
    }
    if haystack.contains("claude") {
        return ("CLAUDE CODE".to_string(), Color::rgb(251, 146, 60));
    }
    if haystack.contains("codex") {
        return ("CODEX".to_string(), Color::rgb(52, 211, 153));
    }
    if haystack.contains("cursor") {
        return ("CURSOR".to_string(), Color::rgb(56, 189, 248));
    }
    if is_internal
        || req.id.starts_with("dn-local-")
        || req.id.starts_with("sb-local-")
        || src_low == "selabar ai"
        || src_low == "selabar"
    {
        return ("SELABAR AI".to_string(), Color::rgb(249, 115, 22));
    }
    if !req.source.trim().is_empty() {
        return (req.source.trim().to_uppercase(), Color::rgb(56, 189, 248));
    }
    if !req.tool.trim().is_empty() {
        return (req.tool.trim().to_uppercase(), Color::rgb(56, 189, 248));
    }
    ("EXTERNAL AI".to_string(), Color::rgb(148, 163, 184))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_provider_badge_maps_providers_and_internal() {
        let oc = ApprovalRequest {
            id: "req-1".into(),
            tool: "opencode".into(),
            ..Default::default()
        };
        assert_eq!(approval_provider_badge(&oc, false).0, "OPENCODE");

        let zc_tool = ApprovalRequest {
            id: "req-2".into(),
            tool: "zcode".into(),
            ..Default::default()
        };
        assert_eq!(approval_provider_badge(&zc_tool, false).0, "ZCODE");

        let zc_src = ApprovalRequest {
            id: "req-3".into(),
            tool: "bash".into(),
            source: "ZCode".into(),
            ..Default::default()
        };
        assert_eq!(approval_provider_badge(&zc_src, false).0, "ZCODE");

        let local = ApprovalRequest {
            id: "dn-local-12-1".into(),
            tool: "shell".into(),
            ..Default::default()
        };
        assert_eq!(approval_provider_badge(&local, true).0, "SELABAR AI");

        let fb = ApprovalRequest::default();
        assert_eq!(approval_provider_badge(&fb, false).0, "EXTERNAL AI");

        assert_eq!(
            notif_primary_action_label("WhatsApp", "web.whatsapp.com", "Budi", "Panggilan suara masuk", false),
            "Open"
        );
        assert_eq!(
            notif_primary_action_label("WhatsApp", "web.whatsapp.com", "Budi", "Halo lagi apa?", false),
            "Reply"
        );
        assert_eq!(
            notif_primary_action_label("ZapFast", "", "Budi", "Sticker", false),
            "Reply"
        );
    }

    #[test]
    fn notif_popup_height_scales_from_compact_to_multiline() {
        let short = notif_popup_height(15.5, false);
        let medium = notif_popup_height(46.5, false);
        let tall = notif_popup_height(140.0, false);
        assert!(short <= 100.0);
        assert!(medium > short);
        assert_eq!(tall, 161.0);
        assert!(notif_popup_height(15.5, true) > short);
        assert_eq!(notif_popup_height(140.0, true), 165.0);
    }
}

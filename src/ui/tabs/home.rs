use crate::backend::{smtc, store::StoreManager, system, web::clean_city_name};
use crate::events::{
    AiLimitItem, BatteryState, LiveUsage, SmtcSessionInfo, UiEvent, UiSender, WeatherGeoCandidate,
    WeatherSnapshot,
};
use crate::logic::lyrics::LyricsState;
use crate::state::{now_unix_ms, tr, CalendarEvent, FocusLogEntry, ReminderItem, Settings, TodoItem};
use crate::ui::companion::{CompanionMood, CompanionRenderer, CompanionState};
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::particles::ParticleBuffers;
use crate::ui::top_bar::ActiveTab;
use crate::ui::widgets::{
    draw_frost_card, draw_icon_btn, draw_pill_btn, CursorKind, HitRegistry, ScrollState,
    TextInputState, TextInputStyle, UiInput,
};
use chrono::{Datelike, Duration as ChronoDur, Local, NaiveDate, TimeZone, Timelike, Weekday};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::f32::consts::PI;

pub fn greeting_localized(hour: u32, is_id: bool) -> &'static str {
    if is_id {
        match hour {
            5..=10 => "Selamat pagi",
            11..=14 => "Selamat siang",
            15..=17 => "Selamat sore",
            _ => "Selamat malam",
        }
    } else {
        match hour {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        }
    }
}

pub fn indonesian_greeting(hour: u32) -> &'static str {
    greeting_localized(hour, false)
}

fn format_date_localized(date: NaiveDate, is_id: bool) -> String {
    if is_id {
        return crate::logic::ask::format_tanggal_id(date);
    }
    let months = [
        "January", "February", "March", "April", "May", "June",
        "July", "August", "September", "October", "November", "December",
    ];
    let mi = (date.month().saturating_sub(1) as usize).min(11);
    let dow = match date.weekday() {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    };
    format!("{}, {} {} {}", dow, months[mi], date.day(), date.year())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeskCardMode {
    #[default]
    Focus,
    Reminder,
}

pub struct HomeTabState {
    pub todo_input: TextInputState,
    pub todo_scroll: ScrollState,
    pub desk_mode: DeskCardMode,
    pub focus_drawer_open: bool,
    pub min_input: TextInputState,
    pub sec_input: TextInputState,
    pub rem_drawer_open: bool,
    pub rem_time_input: TextInputState,
    pub rem_msg_input: TextInputState,
    pub rem_list_scroll: ScrollState,
    pub time_picker_open: bool,
    pub tp_hr_scroll: ScrollState,
    pub tp_min_scroll: ScrollState,
    pub tp_anchor: Rect,
    pub card_w_anim: f32,
    pub music_scrub_frac: Option<f32>,
    pub weather_expanded: bool,
    pub weather_anim: f32,
    pub weather_hover: f32,
    pub weather_search_inp: TextInputState,
    pub weather_scroll: ScrollState,
    pub weather_show_hourly: bool,
    pub weather_search_results: Vec<WeatherGeoCandidate>,
    pub weather_search_busy: bool,
    pub weather_search_dirty_ms: Option<u64>,
    pub weather_search_last_q: String,
    pub comp_dot_pos: f32,
    pub comp_last_mode: u8,
    pub comp_mode_anim: f32,
    pub comp_mode_dir: f32,
    pub desk_mode_anim: f32,
    pub desk_last_mode: DeskCardMode,
    pub clock_last_hr: String,
    pub clock_prev_hr: String,
    pub clock_hr_anim: f32,
    pub clock_last_min: String,
    pub clock_prev_min: String,
    pub clock_min_anim: f32,
}

impl Default for HomeTabState {
    fn default() -> Self {
        Self {
            todo_input: TextInputState::default(),
            todo_scroll: ScrollState::default(),
            desk_mode: DeskCardMode::Focus,
            focus_drawer_open: false,
            min_input: TextInputState::default(),
            sec_input: TextInputState::default(),
            rem_drawer_open: false,
            rem_time_input: TextInputState::default(),
            rem_msg_input: TextInputState::default(),
            rem_list_scroll: ScrollState::default(),
            time_picker_open: false,
            tp_hr_scroll: ScrollState::default(),
            tp_min_scroll: ScrollState::default(),
            tp_anchor: Rect::default(),
            card_w_anim: 244.0,
            music_scrub_frac: None,
            weather_expanded: false,
            weather_anim: 0.0,
            weather_hover: 0.0,
            weather_search_inp: TextInputState::default(),
            weather_scroll: ScrollState::default(),
            weather_show_hourly: false,
            weather_search_results: Vec::new(),
            weather_search_busy: false,
            weather_search_dirty_ms: None,
            weather_search_last_q: String::new(),
            comp_dot_pos: 0.0,
            comp_last_mode: 0,
            comp_mode_anim: 1.0,
            comp_mode_dir: 1.0,
            desk_mode_anim: 1.0,
            desk_last_mode: DeskCardMode::Focus,
            clock_last_hr: String::new(),
            clock_prev_hr: String::new(),
            clock_hr_anim: 1.0,
            clock_last_min: String::new(),
            clock_prev_min: String::new(),
            clock_min_anim: 1.0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct HomeAction {
    pub switch_tab: Option<ActiveTab>,
    pub toggle_focus: bool,
    pub reset_focus: bool,
    pub adjust_focus_minutes: i32,
    pub set_focus_seconds: Option<u32>,
    pub woke_companion: bool,
    pub refresh_ai_usage: bool,
}

enum HomeCardKind {
    Companion(f32),
    Music(f32),
    Tasks(f32),
    Status(f32),
    AiUsage(f32),
    FallbackClock(f32),
}

impl HomeCardKind {
    fn width(&self) -> f32 {
        match *self {
            HomeCardKind::Companion(w)
            | HomeCardKind::Music(w)
            | HomeCardKind::Tasks(w)
            | HomeCardKind::Status(w)
            | HomeCardKind::AiUsage(w)
            | HomeCardKind::FallbackClock(w) => w,
        }
    }
}

fn build_glance_cards(
    settings: &Settings,
    has_media_card: bool,
    ai_limits: &[AiLimitItem],
    focus_running: bool,
    focus_remaining_sec: u32,
    focus_total_sec: u32,
    weather_expanded: bool,
) -> Vec<HomeCardKind> {
    let mut others: Vec<HomeCardKind> = Vec::new();
    if has_media_card && settings.show_music {
        others.push(HomeCardKind::Music(328.0));
    }
    if settings.show_tasks {
        others.push(HomeCardKind::Tasks(200.0));
    }
    if settings.show_status {
        others.push(HomeCardKind::Status(186.0));
    }
    if settings.show_ai_usage {
        let visible_cnt = ai_limits
            .iter()
            .filter(|l| l.installed && !settings.hidden_limits.iter().any(|h| h == &l.id))
            .count()
            .clamp(1, 3);
        let w = (24.0 + visible_cnt as f32 * 80.0).max(116.0);
        others.push(HomeCardKind::AiUsage(w));
    }

    let mut cards: Vec<HomeCardKind> = Vec::new();
    if settings.show_avatar {
        let timer_dirty = focus_running || focus_remaining_sec < focus_total_sec;
        let focus_active = settings.companion_mode == "focus"
            || (timer_dirty && settings.companion_mode != "calendar");
        let weather_detail = weather_expanded
            && settings.show_weather
            && !focus_active
            && settings.companion_mode != "calendar";
        let comp_w = if weather_detail {
            match others.len() {
                0 => 324.0,
                1 => 296.0,
                _ => 268.0,
            }
        } else if focus_active {
            match others.len() {
                0 => 268.0,
                _ => 244.0,
            }
        } else if settings.companion_mode == "calendar" {
            match others.len() {
                0 => 284.0,
                _ => 248.0,
            }
        } else {
            match others.len() {
                0 => if settings.show_weather { 324.0 } else { 276.0 },
                1 => if settings.show_weather { 292.0 } else { 248.0 },
                _ => if settings.show_weather { 256.0 } else { 236.0 },
            }
        };
        cards.push(HomeCardKind::Companion(comp_w));
    }
    for c in others {
        if cards.len() >= 4 {
            break;
        }
        cards.push(c);
    }
    if cards.is_empty() {
        cards.push(HomeCardKind::FallbackClock(240.0));
    }
    cards
}

#[allow(clippy::too_many_arguments)]
pub fn target_glance_size(
    settings: &Settings,
    media: Option<&SmtcSessionInfo>,
    lyrics: &LyricsState,
    ai_limits: &[AiLimitItem],
    focus_running: bool,
    focus_remaining_sec: u32,
    focus_total_sec: u32,
    weather_expanded: bool,
) -> (f32, f32) {
    let has_song = media.map(|m| !m.title.is_empty()).unwrap_or(false);
    let has_media_card = lyrics.show_player_state(has_song);
    let cards = build_glance_cards(
        settings,
        has_media_card,
        ai_limits,
        focus_running,
        focus_remaining_sec,
        focus_total_sec,
        weather_expanded,
    );
    let n = cards.len();
    let sum_w: f32 = cards.iter().map(|c| c.width()).sum();
    let min_w = if n == 1 { 288.0 } else { 320.0 };
    let total_w = (24.0 + sum_w + (n.saturating_sub(1) as f32) * 10.0).max(min_w);
    let timer_dirty = focus_running || focus_remaining_sec < focus_total_sec;
    let focus_active = settings.companion_mode == "focus"
        || (timer_dirty && settings.companion_mode != "calendar");
    let weather_open_now = weather_expanded
        && settings.show_weather
        && settings.show_avatar
        && !focus_active
        && settings.companion_mode != "calendar";
    let total_h = if weather_open_now { 248.0 } else { 188.0 };
    (total_w, total_h)
}

#[allow(clippy::too_many_arguments)]
pub fn draw_glance(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    settings: &Settings,
    custom_photo: &str,
    accent: Color,
    accent_rgb: [u8; 3],
    media: Option<&SmtcSessionInfo>,
    lyrics: &mut LyricsState,
    todos: &[TodoItem],
    calendar_events: &[CalendarEvent],
    live_usage: &LiveUsage,
    battery: &BatteryState,
    ai_limits: &[AiLimitItem],
    weather: Option<&WeatherSnapshot>,
    weather_cache: &HashMap<String, WeatherSnapshot>,
    focus_running: bool,
    focus_remaining_sec: u32,
    focus_total_sec: u32,
    companion_sleeping: bool,
    state: &mut HomeTabState,
    comp_renderer: &mut CompanionRenderer,
    comp_state: &mut CompanionState,
    particles: &mut ParticleBuffers,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) -> HomeAction {
    let mut act = HomeAction::default();
    let has_song = media.map(|m| !m.title.is_empty()).unwrap_or(false);
    let has_media_card = lyrics.show_player_state(has_song);
    let cards = build_glance_cards(
        settings,
        has_media_card,
        ai_limits,
        focus_running,
        focus_remaining_sec,
        focus_total_sec,
        state.weather_expanded,
    );

    let single_card = cards.len() == 1;
    let mut x = notch_rect.x + 12.0;
    let y = notch_rect.y + 40.0;
    let card_h = (notch_rect.h - 52.0).max(136.0);

    for card in cards {
        let cw = if single_card {
            (notch_rect.w - 24.0).max(160.0)
        } else {
            card.width()
        };
        let is_comp = matches!(card, HomeCardKind::Companion(_));
        let h = if is_comp || single_card { card_h } else { 136.0 };
        let cy = if is_comp || single_card {
            y
        } else {
            y + ((card_h - 136.0) * 0.5).max(0.0)
        };
        let rect = Rect::new(x, cy, cw, h);
        match card {
            HomeCardKind::Companion(_) => {
                draw_companion_card(
                    d2d,
                    hits,
                    rect,
                    settings,
                    custom_photo,
                    accent,
                    accent_rgb,
                    focus_running,
                    focus_remaining_sec,
                    focus_total_sec,
                    companion_sleeping,
                    calendar_events,
                    weather,
                    weather_cache,
                    state,
                    comp_renderer,
                    comp_state,
                    particles,
                    store,
                    ui,
                    rt,
                    input,
                    &mut act,
                );
            }
            HomeCardKind::Music(_) => {
                if let Some(m) = media {
                    draw_music_card(d2d, hits, rect, accent, m, lyrics, state, rt, ui, input, &mut act);
                }
            }
            HomeCardKind::Tasks(_) => {
                draw_tasks_preview_card(d2d, hits, rect, accent, settings.is_id(), todos, store, ui, input, &mut act);
            }
            HomeCardKind::Status(_) => {
                draw_status_card(d2d, hits, rect, live_usage, battery, particles, input);
            }
            HomeCardKind::AiUsage(_) => {
                draw_ai_usage_card(
                    d2d,
                    hits,
                    rect,
                    settings,
                    accent_rgb,
                    ai_limits,
                    particles,
                    input,
                    &mut act,
                );
            }
            HomeCardKind::FallbackClock(_) => {
                draw_fallback_clock_card(d2d, hits, rect, settings.is_24h(), settings.is_id(), input, &mut act);
            }
        }
        x += cw + 10.0;
    }

    act
}

fn nearest_upcoming<'a>(events: &'a [CalendarEvent], now_ms: i64) -> Option<&'a CalendarEvent> {
    events
        .iter()
        .filter(|e| {
            if e.end_at > e.at {
                e.end_at >= now_ms
            } else {
                e.at >= now_ms - 300_000
            }
        })
        .min_by_key(|e| e.at)
}

pub fn format_short_date(date: NaiveDate, is_id: bool) -> String {
    let mi = (date.month().saturating_sub(1) as usize).min(11);
    if is_id {
        let short_m = [
            "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
        ];
        let dow = match date.weekday() {
            Weekday::Mon => "Sen",
            Weekday::Tue => "Sel",
            Weekday::Wed => "Rab",
            Weekday::Thu => "Kam",
            Weekday::Fri => "Jum",
            Weekday::Sat => "Sab",
            Weekday::Sun => "Min",
        };
        format!("{}, {} {} {}", dow, date.day(), short_m[mi], date.year())
    } else {
        let short_m = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let dow = match date.weekday() {
            Weekday::Mon => "Mon",
            Weekday::Tue => "Tue",
            Weekday::Wed => "Wed",
            Weekday::Thu => "Thu",
            Weekday::Fri => "Fri",
            Weekday::Sat => "Sat",
            Weekday::Sun => "Sun",
        };
        format!("{}, {} {}, {}", dow, short_m[mi], date.day(), date.year())
    }
}

fn format_event_compact_day(ev: &CalendarEvent, is_id: bool) -> String {
    let today = Local::now().date_naive();
    if let Ok(d) = NaiveDate::parse_from_str(&ev.date, "%Y-%m-%d") {
        if d == today {
            return tr(is_id, "Today", "Hari ini").to_string();
        }
        if d == today + ChronoDur::days(1) {
            return tr(is_id, "Tomorrow", "Besok").to_string();
        }
        let short_m = if is_id {
            ["Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des"]
        } else {
            ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        };
        let mi = (d.month().saturating_sub(1) as usize).min(11);
        return format!("{} {}", short_m[mi], d.day());
    }
    ev.date.clone()
}

fn format_event_day_rel(ev: &CalendarEvent, is_id: bool) -> String {
    let today = Local::now().date_naive();
    if let Ok(d) = NaiveDate::parse_from_str(&ev.date, "%Y-%m-%d") {
        let short_m = if is_id {
            ["Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des"]
        } else {
            ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        };
        let mi = (d.month().saturating_sub(1) as usize).min(11);
        if d == today {
            return format!("{} · {} {}", tr(is_id, "Today", "Hari ini"), short_m[mi], d.day());
        }
        if d == today + ChronoDur::days(1) {
            return format!("{} · {} {}", tr(is_id, "Tomorrow", "Besok"), short_m[mi], d.day());
        }
        return format_short_date(d, is_id);
    }
    ev.date.clone()
}

fn weather_card_gradient(code: i64, is_day: bool) -> (Color, Color) {
    if !is_day {
        return (Color::rgb(24, 38, 68), Color::rgb(48, 70, 114));
    }
    match code {
        0 => (Color::rgb(38, 114, 224), Color::rgb(96, 174, 248)),
        1 | 2 => (Color::rgb(46, 122, 222), Color::rgb(108, 176, 244)),
        3 | 45 | 48 | 51..=67 | 80..=82 => {
            (Color::rgb(64, 83, 104), Color::rgb(108, 126, 144))
        }
        71..=77 | 85 | 86 => (Color::rgb(86, 118, 152), Color::rgb(138, 168, 198)),
        95 | 96 | 99 => (Color::rgb(42, 54, 76), Color::rgb(78, 92, 116)),
        _ => (Color::rgb(64, 83, 104), Color::rgb(108, 126, 144)),
    }
}

fn weather_icon_and_tint(code: i64, is_day: bool) -> (IconId, Color) {
    match code {
        0 => (
            if is_day { IconId::Sun } else { IconId::Moon },
            if is_day { Color::rgb(251, 191, 36) } else { Color::rgb(196, 181, 253) },
        ),
        1 | 2 => (
            if is_day { IconId::CloudSun } else { IconId::Cloud },
            if is_day { Color::rgb(252, 211, 77) } else { Color::rgb(148, 163, 184) },
        ),
        3 => (IconId::Cloud, Color::rgb(148, 163, 184)),
        45 | 48 => (IconId::CloudFog, Color::rgb(148, 163, 184)),
        51 | 53 | 55 | 56 | 57 | 61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => {
            (IconId::CloudRain, Color::rgb(96, 165, 250))
        }
        71 | 73 | 75 | 77 | 85 | 86 => (IconId::CloudSnow, Color::rgb(186, 230, 253)),
        95 | 96 | 99 => (IconId::CloudLightning, Color::rgb(250, 204, 21)),
        _ => (IconId::Cloud, Color::rgb(148, 163, 184)),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_companion_card(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    rect: Rect,
    settings: &Settings,
    custom_photo: &str,
    _album_accent: Color,
    _album_accent_rgb: [u8; 3],
    focus_running: bool,
    focus_remaining_sec: u32,
    focus_total_sec: u32,
    companion_sleeping: bool,
    calendar_events: &[CalendarEvent],
    weather: Option<&WeatherSnapshot>,
    weather_cache: &HashMap<String, WeatherSnapshot>,
    state: &mut HomeTabState,
    comp_renderer: &mut CompanionRenderer,
    comp_state: &mut CompanionState,
    particles: &mut ParticleBuffers,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
    act: &mut HomeAction,
) {
    // Always follow the Companion mascot's own palette (never dark album-art tint)
    // so FOCUS pill, Start button, focus ring, and mode switcher dots stay crisp and legible.
    let accent = Color::from_hex(settings.accent_hex());
    let (mr, mg, mb) = crate::state::hex_to_rgb(settings.accent_hex());
    let accent_rgb = [mr, mg, mb];
    let card_hit = hits.register("card_comp", rect, CursorKind::Arrow, None, input);
    draw_frost_card(d2d, rect, card_hit.hovered, None);

    let mode = settings.companion_mode.as_str();
    let timer_active = focus_running || focus_remaining_sec < focus_total_sec;
    let show_focus = mode == "focus" || (timer_active && mode != "calendar");
    if show_focus || mode == "calendar" || !settings.show_weather {
        state.weather_expanded = false;
    }
    let show_weather_detail = state.weather_expanded && settings.show_weather && !show_focus && mode != "calendar";

    let dt = input.dt.max(0.001);
    let cur_mode_idx: u8 = if show_focus {
        1
    } else if mode == "calendar" {
        2
    } else {
        0
    };
    let dot_k = (1.0 - (-18.0 * dt).exp()).clamp(0.06, 1.0);
    state.comp_dot_pos += (cur_mode_idx as f32 - state.comp_dot_pos) * dot_k;
    if (cur_mode_idx as f32 - state.comp_dot_pos).abs() < 0.002 {
        state.comp_dot_pos = cur_mode_idx as f32;
    }
    if state.comp_last_mode != cur_mode_idx {
        state.comp_mode_dir = if cur_mode_idx > state.comp_last_mode { 1.0 } else { -1.0 };
        state.comp_last_mode = cur_mode_idx;
        state.comp_mode_anim = 0.0;
    }
    state.comp_mode_anim = (state.comp_mode_anim + dt * 5.2).min(1.0);
    let m_ease = 1.0 - (1.0 - state.comp_mode_anim).powi(3);

    let w_target = if show_weather_detail { 1.0 } else { 0.0 };
    let w_k = (1.0 - (-13.5 * dt).exp()).clamp(0.06, 1.0);
    state.weather_anim += (w_target - state.weather_anim) * w_k;
    if (w_target - state.weather_anim).abs() < 0.002 {
        state.weather_anim = w_target;
    }

    let mascot_alpha = if show_focus || mode == "calendar" {
        1.0
    } else {
        (1.0 - state.weather_anim * 1.65).clamp(0.0, 1.0)
    };

    let (comp_r, size, base_rx) = if show_focus {
        (
            Rect::new(rect.x + 12.0, rect.y + 18.0, 84.0, 100.0),
            66.0,
            rect.x + 108.0,
        )
    } else if mode == "calendar" {
        (
            Rect::new(rect.x + 10.0, rect.y + 12.0, 86.0, rect.h - 24.0),
            64.0,
            rect.x + 106.0,
        )
    } else {
        let comp_w = if rect.w >= 285.0 { 98.0 } else { 80.0 };
        let r = Rect::new(rect.x + 6.0, rect.y + 8.0, comp_w, rect.h - 16.0);
        (r, if rect.w >= 285.0 { 68.0 } else { 62.0 }, r.right() + 2.0)
    };

    if mascot_alpha > 0.03 {
        let pushed_m = d2d.push_opacity_layer(comp_r.inset(-6.0, -6.0), mascot_alpha);
        if show_focus && timer_active {
            d2d.push_rounded_clip(rect, 24.0);
            let prog = if focus_total_sec > 0 {
                let p = (1.0 - (focus_remaining_sec as f32 / focus_total_sec as f32)).clamp(0.0, 1.0);
                if focus_running && p < 0.015 { 0.015 } else { p }
            } else {
                0.0
            };
            let ring_r = Rect::new(comp_r.center_x() - 50.0, comp_r.center_y() - 50.0, 100.0, 100.0);
            let tick = if focus_running {
                input.now_ms / 16
            } else {
                (focus_remaining_sec as u64).saturating_mul(100) + 1
            };
            particles.draw_focus_ring(
                d2d,
                "home_focus_ring",
                ring_r,
                prog,
                accent_rgb,
                input.now_ms as f32 / 1000.0,
                focus_running,
                tick,
            );
            d2d.pop_layer();
        }

        comp_state.mood = if focus_running {
            CompanionMood::Focus
        } else if companion_sleeping || settings.companion_mode == "sleep" {
            CompanionMood::Sleep
        } else {
            CompanionMood::Idle
        };
        let comp_clicked = comp_renderer.draw(
            d2d,
            hits,
            "home_comp",
            comp_r,
            size,
            &settings.avatar,
            settings.accent_hex(),
            custom_photo,
            comp_state,
            input,
        );
        if comp_clicked {
            act.woke_companion = true;
        }
        CompanionRenderer::cycle_avatar_on_click(comp_clicked, settings, custom_photo, store, ui);
        if pushed_m {
            d2d.pop_layer();
        }
    }

    let rx = base_rx + (1.0 - m_ease) * 10.0 * state.comp_mode_dir;
    let rw = (rect.right() - base_rx - 10.0).max(60.0);

    let mode_clip_r = Rect::new(base_rx - 4.0, rect.y + 12.0, (rect.right() - base_rx).max(64.0), rect.h - 14.0);
    let mode_fade_alpha = if show_focus || mode == "calendar" {
        m_ease
    } else {
        m_ease * (1.0 - state.weather_anim * 1.55).clamp(0.0, 1.0)
    };

    if show_focus || mode == "calendar" || state.weather_anim < 0.99 {
        let pushed_mf = d2d.push_opacity_layer(mode_clip_r, mode_fade_alpha.max(0.02));

    if show_focus {
        let f_pill_w = (rw - 4.0).clamp(64.0, 108.0);
        let f_pill = Rect::new(rx, rect.y + 24.0, f_pill_w, 19.0);
        let fh = hits.register(
            "home_focus_pill",
            f_pill,
            CursorKind::Pointer,
            Some("Open Focus tab".to_string()),
            input,
        );
        d2d.fill_rounded_rect(
            f_pill,
            9.5,
            accent.with_alpha(if fh.hovered { 1.0 } else { 0.92 }),
        );
        d2d.draw_text(
            tr(settings.is_id(), "FOCUS", "FOKUS"),
            f_pill,
            &TextStyle::default()
                .size(8.5)
                .bold()
                .color(Color::rgb(12, 12, 16))
                .center()
                .vcenter(),
        );
        if fh.clicked {
            act.switch_tab = Some(ActiveTab::Desk);
        }

        let mm = focus_remaining_sec / 60;
        let ss = focus_remaining_sec % 60;
        let t_r = Rect::new(rx, rect.y + 47.0, rw, 34.0);
        let th = hits.register(
            "home_focus_time_open",
            t_r,
            CursorKind::Pointer,
            Some("Open Focus tab".to_string()),
            input,
        );
        d2d.draw_text(
            &format!("{}:{:02}", mm, ss),
            t_r,
            &TextStyle::default()
                .size(26.0)
                .bold()
                .color(if timer_active {
                    accent
                } else {
                    Color::white(if th.hovered { 1.0 } else { 0.95 })
                })
                .vcenter()
                .nowrap(),
        );
        if th.clicked {
            act.switch_tab = Some(ActiveTab::Desk);
        }
        let by = rect.y + 88.0;
        let btn_r = Rect::new(rx, by, 68.0, 26.0);
        let bh = hits.register("home_focus_toggle", btn_r, CursorKind::Pointer, None, input);
        let (btn_bg, btn_fg, btn_lbl) = if focus_running {
            (
                Color::white(if bh.hovered { 0.16 } else { 0.10 }),
                Color::white(0.95),
                tr(settings.is_id(), "Pause", "Jeda"),
            )
        } else {
            (
                accent.with_alpha(if bh.hovered { 1.0 } else { 0.92 }),
                Color::rgb(12, 12, 16),
                if timer_active {
                    tr(settings.is_id(), "Resume", "Lanjut")
                } else {
                    tr(settings.is_id(), "Start", "Mulai")
                },
            )
        };
        d2d.fill_rounded_rect(btn_r, 13.0, btn_bg);
        d2d.draw_text(
            btn_lbl,
            btn_r,
            &TextStyle::default()
                .size(11.0)
                .semibold()
                .color(btn_fg)
                .center()
                .vcenter(),
        );
        if bh.clicked {
            act.toggle_focus = true;
        }
        if timer_active {
            let rr = Rect::new(rx + 74.0, by, 26.0, 26.0);
            d2d.fill_circle(rr.center_x(), rr.center_y(), 13.0, Color::white(0.08));
            if draw_icon_btn(
                d2d,
                hits,
                "home_focus_reset",
                rr,
                IconId::Refresh,
                12.0,
                Color::white(0.60),
                Color::white(0.14),
                Some("Reset timer"),
                input,
            ) {
                act.reset_focus = true;
            }
        } else {
            let rr = Rect::new(rx + 74.0, by, 26.0, 26.0);
            d2d.fill_circle(rr.center_x(), rr.center_y(), 13.0, Color::white(0.08));
            if draw_icon_btn(
                d2d,
                hits,
                "home_focus_open",
                rr,
                IconId::ExternalLink,
                11.5,
                Color::white(0.55),
                Color::white(0.14),
                Some("Set duration"),
                input,
            ) {
                act.switch_tab = Some(ActiveTab::Desk);
            }
        }
    } else if mode == "calendar" {
        let up_zone = Rect::new(rx, rect.y + 24.0, rw, rect.h - 32.0);
        let up_hit = hits.register(
            "home_comp_upcoming_open",
            up_zone,
            CursorKind::Pointer,
            Some("Open Calendar".to_string()),
            input,
        );
        d2d.draw_text(
            tr(settings.is_id(), "UPCOMING", "MENDATANG"),
            Rect::new(rx, rect.y + 20.0, rw, 14.0),
            &TextStyle::default()
                .size(9.5)
                .bold()
                .color(Color::white(0.45)),
        );
        if let Some(ev) = nearest_upcoming(calendar_events, now_unix_ms()) {
            let t_txt = if !ev.end_time.is_empty() {
                format!("{} - {}", ev.time, ev.end_time)
            } else {
                ev.time.clone()
            };
            let t_sz = if ev.end_time.is_empty() { 22.0 } else { 17.5 };
            d2d.draw_text(
                &t_txt,
                Rect::new(rx, rect.y + 38.0, rw, 28.0),
                &TextStyle::default()
                    .size(t_sz)
                    .bold()
                    .color(accent)
                    .vcenter()
                    .nowrap(),
            );
            let meeting = system::detect_meeting_link(&ev.note)
                .or_else(|| system::detect_meeting_link(&ev.title));
            let clean_title = if let Some(ref lk) = meeting {
                let stripped = ev.title.replace(&lk.url, "").trim().to_string();
                if stripped.is_empty() {
                    lk.provider.label().to_string()
                } else {
                    stripped
                }
            } else {
                ev.title.clone()
            };
            d2d.draw_text(
                &clean_title,
                Rect::new(rx, rect.y + 70.0, rw, 20.0),
                &TextStyle::default()
                    .size(12.5)
                    .semibold()
                    .color(Color::white(if up_hit.hovered { 0.98 } else { 0.90 }))
                    .ellipsis(),
            );
            let rel_w = if meeting.is_some() { (rw - 48.0).max(40.0) } else { rw };
            d2d.draw_text(
                &format_event_day_rel(ev, settings.is_id()),
                Rect::new(rx, rect.y + 94.0, rel_w, 16.0),
                &TextStyle::default().size(10.5).color(Color::white(0.55)).ellipsis(),
            );
            let mut join_clicked = false;
            if let Some(lk) = meeting {
                let jr = Rect::new(rect.right() - 52.0, rect.y + 92.0, 42.0, 18.0);
                let jh = hits.register(
                    "home_up_join",
                    jr,
                    CursorKind::Pointer,
                    Some(format!("Join {}", lk.provider.label())),
                    input,
                );
                d2d.fill_rounded_rect(
                    jr,
                    6.0,
                    if jh.hovered {
                        Color::rgb(59, 130, 246)
                    } else {
                        Color::rgb(37, 99, 235)
                    },
                );
                d2d.draw_text(
                    "Join",
                    jr,
                    &TextStyle::default()
                        .size(9.5)
                        .bold()
                        .color(Color::white(0.98))
                        .center()
                        .vcenter(),
                );
                if jh.clicked {
                    join_clicked = true;
                    let lc = lk.clone();
                    rt.spawn(async move {
                        let _ = system::join_meeting_smart(lc).await;
                    });
                }
            }
            if up_hit.clicked && !join_clicked {
                act.switch_tab = Some(ActiveTab::Calendar);
            }
        } else {
            d2d.draw_icon(
                IconId::Calendar,
                Rect::new(rx, rect.y + 44.0, 15.0, 15.0),
                Color::white(0.45),
                1.9,
                1.0,
            );
            d2d.draw_text(
                tr(settings.is_id(), "No upcoming\nevents", "Tidak ada jadwal\nmendatang"),
                Rect::new(rx + 22.0, rect.y + 41.0, rw - 22.0, 36.0),
                &TextStyle::default()
                    .size(11.5)
                    .color(Color::white(if up_hit.hovered { 0.80 } else { 0.50 }))
                    .line_height(15.0),
            );
            if up_hit.clicked {
                act.switch_tab = Some(ActiveTab::Calendar);
            }
        }
    } else {
        // Option A: Default "time" mode (Greeting + animated clock + integrated compact weather pill + date + upcoming calendar event)
        let opt_a_dy = -8.0 * state.weather_anim;
        let allow_opt_a_hit = !show_weather_detail && state.weather_anim < 0.5;
        let now = Local::now();
        let hr24 = now.hour();
        let greet = greeting_localized(hr24, settings.is_id());
        let greet_w = ((rect.right() - 60.0) - rx).max(40.0).min(rw);
        d2d.draw_text(
            greet,
            Rect::new(rx, rect.y + 15.0 + opt_a_dy, greet_w, 16.0),
            &TextStyle::default()
                .size(11.0)
                .medium()
                .color(Color::white(0.54))
                .ellipsis(),
        );

        let is_24h = settings.is_24h();
        let (hr_s, meridiem): (String, Option<&'static str>) = if is_24h {
            (format!("{:02}", hr24), None)
        } else {
            let hr12 = match hr24 % 12 {
                0 => 12,
                h => h,
            };
            (format!("{}", hr12), Some(if hr24 < 12 { "AM" } else { "PM" }))
        };
        let min_s = format!("{:02}", now.minute());

        if state.clock_last_hr.is_empty() {
            state.clock_last_hr = hr_s.clone();
            state.clock_hr_anim = 1.0;
        } else if state.clock_last_hr != hr_s {
            state.clock_prev_hr = std::mem::replace(&mut state.clock_last_hr, hr_s.clone());
            state.clock_hr_anim = 0.0;
        }
        if state.clock_last_min.is_empty() {
            state.clock_last_min = min_s.clone();
            state.clock_min_anim = 1.0;
        } else if state.clock_last_min != min_s {
            state.clock_prev_min = std::mem::replace(&mut state.clock_last_min, min_s.clone());
            state.clock_min_anim = 0.0;
        }
        state.clock_hr_anim = (state.clock_hr_anim + input.dt * 3.4).min(1.0);
        state.clock_min_anim = (state.clock_min_anim + input.dt * 3.4).min(1.0);

        let ease_out = |p: f32| -> f32 {
            let t = p.clamp(0.0, 1.0);
            1.0 - (1.0 - t).powi(3)
        };

        let clk_y = rect.y + 34.0 + opt_a_dy;
        let clk_h = 34.0;
        let clk_sz = if rect.w >= 285.0 { 28.0 } else { 25.5 };
        let clk_st = TextStyle::default()
            .size(clk_sz)
            .semibold()
            .color(Color::white(0.96))
            .vcenter()
            .nowrap();
        let (hr_w, _) = d2d.measure_text(&hr_s, 64.0, &clk_st);
        let (colon_w, _) = d2d.measure_text(":", 24.0, &clk_st);
        let (min_w, _) = d2d.measure_text(&min_s, 64.0, &clk_st);

        let draw_flip_part = |d2d: &mut D2dEngine, x: f32, w: f32, cur: &str, prev: &str, anim: f32| {
            let clip_r = Rect::new(x - 1.0, clk_y, w + 2.0, clk_h);
            d2d.push_clip_rect(clip_r);
            if anim < 0.999 && !prev.is_empty() {
                let p = ease_out(anim);
                d2d.draw_text(
                    prev,
                    Rect::new(x, clk_y + p * 14.0, w + 2.0, clk_h),
                    &clk_st.clone().color(Color::white(0.96 * (1.0 - p))),
                );
                d2d.draw_text(
                    cur,
                    Rect::new(x, clk_y - (1.0 - p) * 14.0, w + 2.0, clk_h),
                    &clk_st.clone().color(Color::white(0.96 * p)),
                );
            } else {
                d2d.draw_text(cur, Rect::new(x, clk_y, w + 2.0, clk_h), &clk_st);
            }
            d2d.pop_clip_rect();
        };

        let mut cx = rx;
        draw_flip_part(d2d, cx, hr_w, &hr_s, &state.clock_prev_hr, state.clock_hr_anim);
        cx += hr_w + 1.0;

        let sec_f = (input.now_ms % 2000) as f32 / 1000.0;
        let pulse = 0.22 + 0.78 * (0.5 + 0.5 * (sec_f * PI).cos());
        d2d.draw_text(
            ":",
            Rect::new(cx, clk_y - 1.5, colon_w + 2.0, clk_h),
            &clk_st.clone().color(accent.with_alpha(pulse)),
        );
        cx += colon_w + 1.0;

        draw_flip_part(d2d, cx, min_w, &min_s, &state.clock_prev_min, state.clock_min_anim);
        cx += min_w + 3.0;

        if let Some(mer) = meridiem {
            let mer_st = TextStyle::default()
                .size(if settings.show_weather { 9.0 } else { 11.0 })
                .semibold()
                .color(Color::white(0.46))
                .nowrap();
            let (mw, _) = d2d.measure_text(mer, 32.0, &mer_st);
            let mer_limit = rect.right() - 10.0;
            if cx + mw <= mer_limit {
                d2d.draw_text(
                    mer,
                    Rect::new(cx, clk_y + 13.0, mw + 2.0, 16.0),
                    &mer_st,
                );
                cx += mw + 3.0;
            }
        }

        if settings.show_weather {
            let (wico, wtint) = weather
                .map(|w| weather_icon_and_tint(w.weather_code, w.is_day))
                .unwrap_or((IconId::CloudSun, Color::rgb(252, 211, 77)));
            let temp_txt = weather
                .filter(|w| w.error.is_empty())
                .map(|w| format!("{}°", w.temp_c.round() as i32))
                .unwrap_or_else(|| "--°".to_string());
            let clean_city = weather
                .filter(|w| w.error.is_empty())
                .map(|w| clean_city_name(&w.city))
                .unwrap_or_default();
            let tip = match weather {
                Some(w) if w.error.is_empty() => format!(
                    "{} · {} (H:{}° L:{}°) — {}",
                    clean_city,
                    w.condition,
                    w.high_c.round() as i32,
                    w.low_c.round() as i32,
                    tr(settings.is_id(), "Click to switch cities", "Klik untuk ganti kota")
                ),
                Some(w) if !w.error.is_empty() => format!("Cuaca: {} — Klik untuk detail", w.error),
                _ => tr(settings.is_id(), "Loading weather... — Click to switch cities", "Memuat cuaca... — Klik untuk ganti kota").to_string(),
            };

            let div_x = cx + 6.0;
            let wx = (cx + 13.0).min(rect.right() - 58.0);
            let avail_w = (rect.right() - wx - 8.0).max(46.0);
            let is_wide = rect.w >= 285.0;

            let wr = if is_wide {
                Rect::new(wx, clk_y - 2.0, avail_w.min(106.0), 38.0)
            } else {
                Rect::new(wx, clk_y + 1.0, avail_w.min(68.0), 33.0)
            };
            let wh = if allow_opt_a_hit {
                hits.register("home_weather_expand", wr, CursorKind::Pointer, Some(tip), input)
            } else {
                crate::ui::widgets::HitResult::default()
            };
            let hov_t = if wh.hovered { 1.0 } else { 0.0 };
            let hk = (1.0 - (-18.0 * dt).exp()).clamp(0.06, 1.0);
            state.weather_hover += (hov_t - state.weather_hover) * hk;

            if div_x + 4.0 < wx && avail_w >= 48.0 {
                d2d.draw_line(
                    div_x,
                    clk_y + 5.0,
                    div_x,
                    clk_y + 29.0,
                    1.0,
                    Color::white(0.08),
                );
            }
            if state.weather_hover > 0.01 {
                d2d.fill_rounded_rect(wr, 9.0, Color::white(0.085 * state.weather_hover));
                d2d.stroke_rounded_rect(wr, 9.0, 1.0, Color::white(0.10 * state.weather_hover));
            }

            let ico_sz = if is_wide { 15.0 } else { 13.0 };
            let ico_x = wr.x + if is_wide { 6.0 } else { 4.0 };
            let ico_y = wr.y + if is_wide { 4.0 } else { 3.0 };
            d2d.draw_icon(
                wico,
                Rect::new(ico_x, ico_y, ico_sz, ico_sz),
                wtint,
                1.9,
                1.0,
            );
            let temp_st = TextStyle::default()
                .size(if is_wide { 16.5 } else { 13.5 })
                .semibold()
                .color(Color::white(0.95))
                .vcenter()
                .nowrap();
            let temp_x = ico_x + ico_sz + 4.0;
            d2d.draw_text(
                &temp_txt,
                Rect::new(temp_x, wr.y + 1.0, (wr.right() - temp_x - 3.0).max(20.0), 19.0),
                &temp_st,
            );

            let sub_lbl = if !clean_city.is_empty() {
                clean_city
            } else {
                weather
                    .filter(|w| w.error.is_empty())
                    .map(|w| w.condition.clone())
                    .unwrap_or_else(|| tr(settings.is_id(), "Weather", "Cuaca").to_string())
            };
            d2d.draw_text(
                &sub_lbl,
                Rect::new(
                    ico_x,
                    wr.y + if is_wide { 21.0 } else { 18.0 },
                    (wr.w - if is_wide { 10.0 } else { 6.0 }).max(32.0),
                    13.0,
                ),
                &TextStyle::default()
                    .size(if is_wide { 9.5 } else { 8.6 })
                    .color(Color::white(0.50))
                    .vcenter()
                    .ellipsis(),
            );

            if wh.clicked {
                state.weather_expanded = true;
                state.weather_show_hourly = false;
            }
        }

        let date_s = if settings.is_id() {
            format_short_date(now.date_naive(), true)
        } else {
            let full = format_date_localized(now.date_naive(), false);
            let probe = TextStyle::default().size(10.5).medium();
            let (dw, _) = d2d.measure_text(&full, 300.0, &probe);
            if dw <= rw {
                full
            } else {
                format_short_date(now.date_naive(), false)
            }
        };
        let date_st = TextStyle::default().size(10.5).medium().color(Color::white(0.50)).ellipsis();
        d2d.draw_text(&date_s, Rect::new(rx, rect.y + 73.0 + opt_a_dy, rw, 18.0), &date_st);

        if let Some(ev) = nearest_upcoming(calendar_events, now_unix_ms()) {
            let up_r = Rect::new(rx, rect.bottom() - 31.0 + opt_a_dy, rw, 20.0);
            let uh = if allow_opt_a_hit {
                hits.register(
                    "home_comp_cal_line",
                    up_r,
                    CursorKind::Pointer,
                    Some("Open Calendar".to_string()),
                    input,
                )
            } else {
                crate::ui::widgets::HitResult::default()
            };
            d2d.fill_circle(up_r.x + 3.0, up_r.center_y(), 2.5, accent);
            let ev_time = crate::state::format_hhmm_str(&ev.time, is_24h);
            d2d.draw_text(
                &format!("{} {} · {}", format_event_compact_day(ev, settings.is_id()), ev_time, ev.title),
                Rect::new(up_r.x + 10.0, up_r.y, (up_r.w - 10.0).max(20.0), up_r.h),
                &TextStyle::default()
                    .size(10.5)
                    .medium()
                    .color(Color::white(if uh.hovered { 0.96 } else { 0.72 }))
                    .vcenter()
                    .ellipsis(),
            );
            if uh.clicked {
                act.switch_tab = Some(ActiveTab::Calendar);
            }
        }
    }
        if pushed_mf {
            d2d.pop_layer();
        }
    }

    if state.weather_anim > 0.04 && settings.show_weather && !show_focus && mode != "calendar" {
        let is_id = settings.is_id();
        let w_alpha = ((state.weather_anim - 0.22) / 0.78).clamp(0.0, 1.0);
        let w_ease = 1.0 - (1.0 - w_alpha).powi(3);
        let wy_off = (1.0 - w_ease) * 10.0;
        let allow_opt_b_hit = state.weather_anim >= 0.45;
        let pushed_wb = d2d.push_opacity_layer(rect, w_ease.max(0.02));

        // Top controls bar: Back arrow + Apple Weather Pill Search + Hourly toggle (cleanly left of 3 dots)
        let top_y = rect.y + 9.0 + wy_off;
        let back_r = Rect::new(rect.x + 10.0, top_y, 24.0, 24.0);
        if allow_opt_b_hit {
            d2d.fill_circle(back_r.center_x(), back_r.center_y(), 11.5, Color::white(0.07));
            if draw_icon_btn(
                d2d,
                hits,
                "home_weather_collapse",
                back_r,
                IconId::ChevronLeft,
                12.5,
                Color::white(0.84),
                Color::white(0.14),
                Some(tr(is_id, "Back to clock", "Kembali ke jam")),
                input,
            ) {
                state.weather_expanded = false;
                state.weather_show_hourly = false;
                state.weather_search_inp.clear();
                state.weather_search_results.clear();
                state.weather_search_last_q.clear();
                state.weather_search_dirty_ms = None;
            }
        } else {
            d2d.fill_circle(back_r.center_x(), back_r.center_y(), 11.5, Color::white(0.07));
            d2d.draw_icon(
                IconId::ChevronLeft,
                back_r.inset(6.0, 6.0),
                Color::white(0.75),
                2.0,
                1.0,
            );
        }

        let right_reserve = 56.0; // space for top-right 3 companion dots
        let tog_r = Rect::new(rect.right() - right_reserve - 24.0, top_y, 24.0, 24.0);
        if allow_opt_b_hit {
            d2d.fill_circle(
                tog_r.center_x(),
                tog_r.center_y(),
                11.5,
                Color::white(if state.weather_show_hourly { 0.16 } else { 0.065 }),
            );
            if draw_icon_btn(
                d2d,
                hits,
                "home_weather_mode_tog",
                tog_r,
                if state.weather_show_hourly { IconId::MapPin } else { IconId::Clock },
                12.0,
                Color::white(if state.weather_show_hourly { 0.96 } else { 0.72 }),
                Color::white(0.15),
                Some(if state.weather_show_hourly {
                    tr(is_id, "Saved cities", "Daftar kota")
                } else {
                    tr(is_id, "Hourly forecast", "Prakiraan per jam")
                }),
                input,
            ) {
                state.weather_show_hourly = !state.weather_show_hourly;
            }
        }

        let search_x = back_r.right() + 6.0;
        let search_w = (tog_r.x - search_x - 6.0).max(76.0);
        let search_r = Rect::new(search_x, top_y, search_w, 24.0);
        let mut s_style = TextInputStyle::capsule(24.0);
        s_style.pad_left = 26.0;
        s_style.pad_right = if state.weather_search_inp.text.is_empty() { 10.0 } else { 24.0 };
        let s_act = if allow_opt_b_hit {
            state.weather_search_inp.draw_styled(
                d2d,
                hits,
                "home_weather_search",
                search_r,
                tr(is_id, "Search", "Cari kota"),
                false,
                Some(TextStyle::default().size(11.0).color(Color::white(0.92)).vcenter().nowrap()),
                &s_style,
                input,
            )
        } else {
            d2d.fill_rounded_rect(search_r, 12.0, Color::white(0.05));
            crate::ui::widgets::TextInputAction::default()
        };
        d2d.draw_icon(
            IconId::Search,
            Rect::new(search_r.x + 8.5, search_r.center_y() - 6.0, 12.0, 12.0),
            Color::white(0.48),
            1.9,
            1.0,
        );
        if allow_opt_b_hit && !state.weather_search_inp.text.is_empty() {
            let clr_r = Rect::new(search_r.right() - 20.0, search_r.center_y() - 8.0, 16.0, 16.0);
            if draw_icon_btn(
                d2d,
                hits,
                "home_weather_search_clr",
                clr_r,
                IconId::Close,
                9.5,
                Color::white(0.55),
                Color::white(0.12),
                Some(tr(is_id, "Clear search", "Hapus pencarian")),
                input,
            ) {
                state.weather_search_inp.clear();
                state.weather_search_results.clear();
                state.weather_search_last_q.clear();
                state.weather_search_dirty_ms = None;
            }
        }

        if s_act.changed {
            let q_now = state.weather_search_inp.text.trim().to_string();
            if q_now.is_empty() {
                state.weather_search_results.clear();
                state.weather_search_last_q.clear();
                state.weather_search_dirty_ms = None;
                state.weather_search_busy = false;
            } else {
                state.weather_search_dirty_ms = Some(input.now_ms);
            }
        }
        let q_trim = state.weather_search_inp.text.trim().to_string();
        if q_trim.chars().count() >= 2 && !state.weather_search_busy {
            let debounced = state
                .weather_search_dirty_ms
                .is_some_and(|t0| input.now_ms.saturating_sub(t0) >= 320);
            if (s_act.submitted || debounced) && q_trim != state.weather_search_last_q {
                state.weather_search_dirty_ms = None;
                state.weather_search_last_q = q_trim.clone();
                state.weather_search_busy = true;
                let u = ui.clone();
                let q_send = q_trim.clone();
                rt.spawn(async move {
                    let (results, error) = match crate::backend::web::search_weather_cities(&q_send, is_id).await {
                        Ok(list) => (list, String::new()),
                        Err(e) => (Vec::new(), e),
                    };
                    u.send(UiEvent::WeatherCitySearchResult {
                        query: q_send,
                        results,
                        error,
                    });
                });
            }
        }

        let body_r = Rect::new(
            rect.x + 10.0,
            rect.y + 39.0 + wy_off,
            (rect.w - 20.0).max(60.0),
            (rect.h - 46.0).max(52.0),
        );

        let mut pick_candidate: Option<WeatherGeoCandidate> = None;
        if !q_trim.is_empty() {
            let item_h = 34.0;
            let gap = 5.0;
            let content_h = (state.weather_search_results.len() as f32) * (item_h + gap);
            state.weather_scroll.update_bounds(body_r.h, content_h, input);
            if allow_opt_b_hit {
                state.weather_scroll.handle_wheel(body_r, false, input);
            }
            d2d.push_clip_rect(body_r);
            if state.weather_search_busy && state.weather_search_results.is_empty() {
                d2d.draw_text(
                    tr(is_id, "Searching cities...", "Mencari kota..."),
                    body_r,
                    &TextStyle::default().size(11.0).color(Color::white(0.55)).center().vcenter(),
                );
            } else if state.weather_search_results.is_empty() {
                let msg = if q_trim.chars().count() < 2 {
                    tr(is_id, "Type at least 2 characters", "Ketik minimal 2 huruf")
                } else {
                    tr(is_id, "No matching cities found", "Kota tidak ditemukan")
                };
                d2d.draw_text(
                    msg,
                    body_r,
                    &TextStyle::default().size(11.0).color(Color::white(0.48)).center().vcenter(),
                );
            } else {
                let mut ry = body_r.y - state.weather_scroll.offset;
                for (idx, cand) in state.weather_search_results.iter().enumerate() {
                    let row_r = Rect::new(body_r.x, ry, body_r.w, item_h);
                    if row_r.bottom() >= body_r.y && row_r.y <= body_r.bottom() {
                        let ch = if allow_opt_b_hit {
                            hits.register(
                                format!("home_wsearch_res_{}", idx),
                                row_r,
                                CursorKind::Pointer,
                                Some(tr(is_id, "Add & select city", "Tambah & pilih kota").to_string()),
                                input,
                            )
                        } else {
                            crate::ui::widgets::HitResult::default()
                        };
                        d2d.fill_rounded_rect(
                            row_r,
                            10.0,
                            Color::white(if ch.hovered { 0.12 } else { 0.06 }),
                        );
                        d2d.stroke_rounded_rect(
                            row_r,
                            10.0,
                            1.0,
                            Color::white(if ch.hovered { 0.22 } else { 0.08 }),
                        );
                        let sub = [cand.admin.as_str(), cand.country.as_str()]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(", ");
                        d2d.draw_text(
                            &cand.name,
                            Rect::new(row_r.x + 10.0, row_r.y + 3.0, row_r.w - 38.0, 15.0),
                            &TextStyle::default()
                                .size(11.5)
                                .semibold()
                                .color(Color::white(0.95))
                                .vcenter()
                                .ellipsis(),
                        );
                        d2d.draw_text(
                            &sub,
                            Rect::new(row_r.x + 10.0, row_r.y + 18.0, row_r.w - 38.0, 12.0),
                            &TextStyle::default()
                                .size(9.2)
                                .color(Color::white(0.52))
                                .vcenter()
                                .ellipsis(),
                        );
                        d2d.draw_icon(
                            IconId::Plus,
                            Rect::new(row_r.right() - 24.0, row_r.center_y() - 6.0, 12.0, 12.0),
                            Color::white(if ch.hovered { 0.96 } else { 0.56 }),
                            2.0,
                            1.0,
                        );
                        if ch.clicked {
                            pick_candidate = Some(cand.clone());
                        }
                    }
                    ry += item_h + gap;
                }
            }
            d2d.pop_clip_rect();
            if s_act.submitted && pick_candidate.is_none() {
                if let Some(first) = state.weather_search_results.first() {
                    pick_candidate = Some(first.clone());
                }
            }
        } else if state.weather_show_hourly {
            if let Some(w) = weather.filter(|w| w.error.is_empty()) {
                let (wico, wtint) = weather_icon_and_tint(w.weather_code, w.is_day);
                d2d.draw_text(
                    &clean_city_name(&w.city),
                    Rect::new(body_r.x + 2.0, body_r.y, body_r.w - 86.0, 18.0),
                    &TextStyle::default().size(12.5).semibold().color(Color::white(0.94)).vcenter().ellipsis(),
                );
                d2d.draw_text(
                    &format!("{}°", w.temp_c.round() as i32),
                    Rect::new(body_r.x + 2.0, body_r.y + 18.0, 64.0, 26.0),
                    &TextStyle::default().size(22.0).bold().color(Color::white(0.96)).vcenter(),
                );
                d2d.draw_icon(
                    wico,
                    Rect::new(body_r.right() - 96.0, body_r.y + 4.0, 14.0, 14.0),
                    wtint,
                    1.9,
                    1.0,
                );
                d2d.draw_text(
                    &w.condition,
                    Rect::new(body_r.right() - 78.0, body_r.y + 2.0, 76.0, 16.0),
                    &TextStyle::default().size(10.5).medium().color(Color::white(0.88)).right().vcenter().ellipsis(),
                );
                d2d.draw_text(
                    &format!("H:{}° L:{}°", w.high_c.round() as i32, w.low_c.round() as i32),
                    Rect::new(body_r.right() - 88.0, body_r.y + 18.0, 86.0, 14.0),
                    &TextStyle::default().size(9.5).color(Color::white(0.55)).right().vcenter(),
                );
                d2d.draw_line(
                    body_r.x + 2.0,
                    body_r.y + 47.0,
                    body_r.right() - 2.0,
                    body_r.y + 47.0,
                    1.0,
                    Color::white(0.08),
                );
                let strip_r = Rect::new(body_r.x, body_r.y + 52.0, body_r.w, (body_r.h - 54.0).max(52.0));
                if !w.hourly.is_empty() {
                    let max_cols = if rect.w >= 280.0 { 6 } else { 5 };
                    let count = w.hourly.len().min(max_cols).max(1);
                    let col_w = strip_r.w / count as f32;
                    for (idx, pt) in w.hourly.iter().take(count).enumerate() {
                        let col_x = strip_r.x + idx as f32 * col_w;
                        let col_r = Rect::new(col_x, strip_r.y, col_w, strip_r.h);
                        if idx == 0 {
                            d2d.fill_rounded_rect(col_r.inset(2.0, 1.0), 9.0, Color::white(0.055));
                        }
                        d2d.draw_text(
                            &pt.hour_label,
                            Rect::new(col_x, col_r.y + 6.0, col_w, 14.0),
                            &TextStyle::default()
                                .size(9.5)
                                .medium()
                                .color(Color::white(if idx == 0 { 0.90 } else { 0.56 }))
                                .center()
                                .vcenter(),
                        );
                        let (h_ico, h_tint) = weather_icon_and_tint(pt.weather_code, pt.is_day);
                        d2d.draw_icon(
                            h_ico,
                            Rect::new(col_r.center_x() - 7.5, col_r.center_y() - 7.5, 15.0, 15.0),
                            h_tint,
                            1.85,
                            1.0,
                        );
                        d2d.draw_text(
                            &format!("{}°", pt.temp_c.round() as i32),
                            Rect::new(col_x, col_r.bottom() - 20.0, col_w, 15.0),
                            &TextStyle::default()
                                .size(11.0)
                                .semibold()
                                .color(Color::white(0.95))
                                .center()
                                .vcenter(),
                        );
                    }
                }
            } else {
                d2d.draw_text(
                    tr(is_id, "Hourly forecast unavailable", "Prakiraan per jam belum tersedia"),
                    body_r,
                    &TextStyle::default().size(11.0).color(Color::white(0.45)).center().vcenter(),
                );
            }
        } else {
            // Default Foto 1 Apple Weather Saved Cities list
            let mut city_rows: Vec<(String, String, Option<WeatherSnapshot>, bool)> = Vec::new();
            let active_loc = settings.weather_location.trim();
            let my_snap = weather_cache
                .get("")
                .cloned()
                .or_else(|| weather.filter(|w| w.auto_detected && w.error.is_empty()).cloned());
            city_rows.push((
                String::new(),
                tr(is_id, "My Location", "Lokasi Saya").to_string(),
                my_snap,
                active_loc.is_empty(),
            ));
            for c in &settings.weather_saved_cities {
                let c_clean = clean_city_name(c);
                let ck = c.trim().to_lowercase();
                let snap = weather_cache.get(&ck).cloned().or_else(|| {
                    weather
                        .filter(|w| {
                            w.error.is_empty()
                                && clean_city_name(&w.city).eq_ignore_ascii_case(&c_clean)
                        })
                        .cloned()
                });
                let is_sel = !active_loc.is_empty() && active_loc.eq_ignore_ascii_case(c);
                city_rows.push((c.clone(), c_clean, snap, is_sel));
            }

            let card_h_item = 56.0;
            let gap = 6.0;
            let total_content_h = (city_rows.len() as f32) * (card_h_item + gap);
            state.weather_scroll.update_bounds(body_r.h, total_content_h, input);
            if allow_opt_b_hit {
                state.weather_scroll.handle_wheel(body_r, false, input);
            }
            d2d.push_clip_rect(body_r);

            let mut cy = body_r.y - state.weather_scroll.offset;
            let mut next_loc_patch: Option<String> = None;
            let mut remove_city_idx: Option<usize> = None;
            let mut open_hourly = false;

            for (idx, (raw_key, title, snap_opt, is_active)) in city_rows.iter().enumerate() {
                let cr = Rect::new(body_r.x, cy, body_r.w, card_h_item);
                if cr.bottom() >= body_r.y && cr.y <= body_r.bottom() {
                    let (top_c, bot_c) = snap_opt
                        .as_ref()
                        .filter(|w| w.error.is_empty())
                        .map(|w| weather_card_gradient(w.weather_code, w.is_day))
                        .unwrap_or((Color::rgb(52, 68, 92), Color::rgb(82, 98, 122)));
                    d2d.fill_linear_rounded_rect(
                        cr,
                        12.0,
                        (cr.x, cr.y),
                        (cr.right(), cr.bottom()),
                        &[(0.0, top_c), (1.0, bot_c)],
                    );
                    let hovered = allow_opt_b_hit && cr.contains(input.mouse_x, input.mouse_y);
                    if *is_active {
                        d2d.stroke_rounded_rect(cr, 12.0, 2.0, Color::rgb(37, 150, 255));
                    } else if hovered {
                        d2d.stroke_rounded_rect(cr, 12.0, 1.1, Color::white(0.32));
                    } else {
                        d2d.stroke_rounded_rect(cr, 12.0, 1.0, Color::white(0.10));
                    }

                    let mut del_clicked = false;
                    if idx > 0 && hovered && allow_opt_b_hit {
                        let dr = Rect::new(cr.right() - 20.0, cr.y + 4.0, 16.0, 16.0);
                        d2d.fill_circle(dr.center_x(), dr.center_y(), 7.5, Color::rgba(0, 0, 0, 0.42));
                        if draw_icon_btn(
                            d2d,
                            hits,
                            &format!("home_wcity_del_{}", idx),
                            dr,
                            IconId::Close,
                            9.0,
                            Color::white(0.88),
                            Color::rgba(239, 68, 68, 0.55),
                            Some(tr(is_id, "Remove city", "Hapus kota")),
                            input,
                        ) {
                            del_clicked = true;
                            remove_city_idx = Some(idx - 1);
                        }
                    }

                    let body_hit = if allow_opt_b_hit && !del_clicked {
                        hits.register(
                            format!("home_wcity_{}", idx),
                            cr,
                            CursorKind::Pointer,
                            Some(if *is_active {
                                tr(is_id, "Click for hourly forecast", "Klik untuk prakiraan per jam").to_string()
                            } else {
                                tr(is_id, "Switch active city", "Pilih kota ini").to_string()
                            }),
                            input,
                        )
                    } else {
                        crate::ui::widgets::HitResult::default()
                    };

                    let left_w = (cr.w - 74.0).max(80.0);
                    d2d.draw_text(
                        title,
                        Rect::new(cr.x + 12.0, cr.y + 6.0, left_w, 16.0),
                        &TextStyle::default()
                            .size(12.5)
                            .bold()
                            .color(Color::white(0.98))
                            .vcenter()
                            .ellipsis(),
                    );
                    if idx == 0 {
                        let sub_city = snap_opt
                            .as_ref()
                            .filter(|w| w.error.is_empty() && !w.city.is_empty())
                            .map(|w| clean_city_name(&w.city))
                            .unwrap_or_else(|| tr(is_id, "Detecting...", "Mendeteksi...").to_string());
                        d2d.draw_text(
                            &sub_city,
                            Rect::new(cr.x + 12.0, cr.y + 22.0, left_w, 13.0),
                            &TextStyle::default()
                                .size(9.8)
                                .medium()
                                .color(Color::white(0.86))
                                .vcenter()
                                .ellipsis(),
                        );
                    }
                    let cond_txt = snap_opt
                        .as_ref()
                        .filter(|w| w.error.is_empty())
                        .map(|w| w.condition.as_str())
                        .unwrap_or_else(|| tr(is_id, "Updating...", "Memuat..."));
                    d2d.draw_text(
                        cond_txt,
                        Rect::new(cr.x + 12.0, cr.bottom() - 18.0, left_w, 13.0),
                        &TextStyle::default()
                            .size(9.8)
                            .color(Color::white(0.84))
                            .vcenter()
                            .ellipsis(),
                    );

                    let t_str = snap_opt
                        .as_ref()
                        .filter(|w| w.error.is_empty())
                        .map(|w| format!("{}°", w.temp_c.round() as i32))
                        .unwrap_or_else(|| "--°".to_string());
                    d2d.draw_text(
                        &t_str,
                        Rect::new(cr.right() - 68.0, cr.y + 4.0, 56.0, cr.h - 8.0),
                        &TextStyle::default()
                            .size(25.0)
                            .color(Color::white(0.98))
                            .right()
                            .vcenter()
                            .nowrap(),
                    );

                    if body_hit.clicked && !del_clicked {
                        if *is_active {
                            open_hourly = true;
                        } else {
                            next_loc_patch = Some(raw_key.clone());
                        }
                    }
                }
                cy += card_h_item + gap;
            }
            d2d.pop_clip_rect();

            if let Some(rm_i) = remove_city_idx {
                let mut next_cities = settings.weather_saved_cities.clone();
                if rm_i < next_cities.len() {
                    let removed = next_cities.remove(rm_i);
                    let mut m = Map::new();
                    m.insert("weatherSavedCities".to_string(), Value::from(next_cities));
                    if settings.weather_location.trim().eq_ignore_ascii_case(&removed) {
                        m.insert("weatherLocation".to_string(), Value::String(String::new()));
                    }
                    store.patch_settings(Some(ui), m);
                }
            } else if let Some(loc_key) = next_loc_patch {
                let cache_key = loc_key.trim().to_lowercase();
                if let Some(cached) = weather_cache.get(&cache_key).cloned() {
                    ui.send(UiEvent::WeatherUpdated(cached));
                }
                let mut m = Map::new();
                m.insert("weatherLocation".to_string(), Value::String(loc_key));
                store.patch_settings(Some(ui), m);
            } else if open_hourly {
                state.weather_show_hourly = true;
            }
        }

        if let Some(cand) = pick_candidate {
            let mut next_cities = settings.weather_saved_cities.clone();
            if !next_cities.iter().any(|c| c.eq_ignore_ascii_case(&cand.name)) {
                next_cities.push(cand.name.clone());
                if next_cities.len() > 8 {
                    next_cities.truncate(8);
                }
            }
            let mut m = Map::new();
            m.insert("weatherSavedCities".to_string(), Value::from(next_cities));
            m.insert("weatherLocation".to_string(), Value::String(cand.name.clone()));
            store.patch_settings(Some(ui), m);
            state.weather_search_inp.clear();
            state.weather_search_results.clear();
            state.weather_search_last_q.clear();
            state.weather_search_dirty_ms = None;
            let u = ui.clone();
            let c_name = cand.name.clone();
            let lat = cand.lat;
            let lon = cand.lon;
            rt.spawn(async move {
                if let Ok(snap) =
                    crate::backend::web::fetch_weather_snapshot_by_coords(lat, lon, c_name.clone(), false, is_id)
                        .await
                {
                    u.send(UiEvent::WeatherCitySnapshot {
                        key: c_name.to_lowercase(),
                        snapshot: snap.clone(),
                    });
                    u.send(UiEvent::WeatherUpdated(snap));
                }
            });
        }

        if pushed_wb {
            d2d.pop_layer();
        }
    }

    // Animated Mode switcher dots top-right: ONLY 3 dots (Clock, Focus, Upcoming Calendar)
    let modes = [("time", "Clock"), ("focus", "Focus"), ("calendar", "Upcoming")];
    let mut dot_widths = [5.0f32; 3];
    for idx in 0..3 {
        let prox = (1.0 - (state.comp_dot_pos - idx as f32).abs()).clamp(0.0, 1.0);
        dot_widths[idx] = 5.0 + 9.0 * prox;
    }
    let dot_gap = 4.5f32;
    let total_dots_w = dot_widths.iter().sum::<f32>() + dot_gap * 2.0;
    let mut dx = rect.right() - 12.0 - total_dots_w;
    for (idx, (m_key, m_tip)) in modes.iter().enumerate() {
        let dw = dot_widths[idx];
        let hit_r = Rect::new(dx - 3.5, rect.y + 8.5, dw + 7.0, 14.0);
        let mh = hits.register(
            format!("comp_mode_{}", m_key),
            hit_r,
            CursorKind::Pointer,
            Some((*m_tip).to_string()),
            input,
        );
        let prox = (1.0 - (state.comp_dot_pos - idx as f32).abs()).clamp(0.0, 1.0);
        let base_col = Color::white(if mh.hovered { 0.72 } else { 0.30 });
        let dot_col = base_col.lerp(accent, prox);
        d2d.fill_rounded_rect(Rect::new(dx, rect.y + 13.0, dw, 5.0), 2.5, dot_col);
        if mh.clicked {
            state.weather_expanded = false;
            let mut patch = Map::new();
            patch.insert("companionMode".to_string(), Value::String((*m_key).to_string()));
            store.patch_settings(Some(ui), patch);
        }
        dx += dw + dot_gap;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_music_card(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    rect: Rect,
    accent: Color,
    m: &SmtcSessionInfo,
    lyrics: &mut LyricsState,
    state: &mut HomeTabState,
    rt: &tokio::runtime::Handle,
    ui: &UiSender,
    input: &UiInput,
    act: &mut HomeAction,
) {
    let ch = hits.register("card_music", rect, CursorKind::Arrow, None, input);
    let tint_col = m
        .accent_tint
        .map(|(r, g, b)| Color::rgb(r, g, b))
        .unwrap_or(accent);
    draw_frost_card(d2d, rect, ch.hovered, None);

    d2d.push_rounded_clip(rect, 24.0);
    d2d.fill_radial_glow(
        rect.x + 62.0,
        rect.center_y(),
        118.0,
        88.0,
        tint_col.with_alpha(0.32),
        tint_col.with_alpha(0.0),
    );
    d2d.pop_layer();

    let art_r = Rect::new(rect.x + 14.0, rect.y + 22.0, 92.0, 92.0);
    let art_hit = hits.register(
        "home_art",
        art_r,
        CursorKind::Pointer,
        Some("Open lyrics player".to_string()),
        input,
    );
    if let Some(thumb) = m.thumbnail_bytes.as_deref().filter(|b| !b.is_empty()) {
        let key = format!("smtc:{}:{}:{}", m.artist, m.album, thumb.len());
        d2d.draw_image_bytes(&key, thumb, art_r, 16.0, 1.0, true);
    } else {
        d2d.fill_rounded_rect(art_r, 16.0, Color::white(0.08));
        d2d.draw_icon(IconId::Music, art_r.inset(28.0, 28.0), Color::white(0.65), 1.8, 1.0);
    }
    if art_hit.clicked {
        act.switch_tab = Some(ActiveTab::Music);
    }

    let rx = art_r.right() + 14.0;
    let rw = (rect.right() - rx - 14.0).max(80.0);

    d2d.draw_text(
        &m.title,
        Rect::new(rx, rect.y + 18.0, rw, 20.0),
        &TextStyle::default()
            .size(13.0)
            .semibold()
            .color(Color::white(0.95))
            .ellipsis(),
    );
    let sub = if m.artist.is_empty() { "Media" } else { &m.artist };
    d2d.draw_text(
        sub,
        Rect::new(rx, rect.y + 38.0, rw, 16.0),
        &TextStyle::default()
            .size(11.0)
            .color(Color::white(0.54))
            .ellipsis(),
    );

    if lyrics.status == "synced" && !lyrics.current_line_text().is_empty() {
        let lyr_col = tint_col.lerp(Color::white(1.0), 0.62);
        d2d.draw_text(
            lyrics.current_line_text(),
            Rect::new(rx, rect.y + 56.0, rw, 16.0),
            &TextStyle::default()
                .size(11.0)
                .bold()
                .color(lyr_col)
                .ellipsis(),
        );
    }

    let eff_dur_ms = if m.duration_sec > 1.0 {
        (m.duration_sec * 1000.0) as u64
    } else if lyrics.dur_ms > 1000 {
        lyrics.dur_ms
    } else {
        lyrics
            .lines
            .last()
            .map(|l| l.t_ms.saturating_add(4_000))
            .unwrap_or(0)
    };
    let bar_hit_r = Rect::new(rx, rect.y + 74.0, rw, 14.0);
    let seek_h = hits.register("home_seek", bar_hit_r, CursorKind::Pointer, None, input);
    if eff_dur_ms > 0 && (seek_h.down || (state.music_scrub_frac.is_some() && input.left_down)) {
        let p = ((input.mouse_x - rx) / rw.max(1.0)).clamp(0.0, 1.0);
        state.music_scrub_frac = Some(p);
    } else if let Some(p) = state.music_scrub_frac.take() {
        if eff_dur_ms > 0 {
            let target_ms = (p as f64 * eff_dur_ms as f64) as u64;
            let sec = target_ms as f64 / 1000.0;
            lyrics.seek_local(target_ms);
            smtc::seek_and_refresh(rt, ui, sec, &m.source_app_id, &m.title);
        }
    } else if seek_h.clicked && eff_dur_ms > 0 {
        let p = ((input.mouse_x - rx) / rw.max(1.0)).clamp(0.0, 1.0);
        let target_ms = (p as f64 * eff_dur_ms as f64) as u64;
        let sec = target_ms as f64 / 1000.0;
        lyrics.seek_local(target_ms);
        smtc::seek_and_refresh(rt, ui, sec, &m.source_app_id, &m.title);
    }
    let frac = if let Some(p) = state.music_scrub_frac {
        p
    } else if eff_dur_ms > 0 {
        ((lyrics.cur_ms() as f64 / eff_dur_ms as f64) as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bar_y = bar_hit_r.center_y() - 2.0;
    d2d.fill_rounded_rect(Rect::new(rx, bar_y, rw, 4.0), 2.0, Color::white(0.14));
    if frac > 0.001 {
        d2d.fill_rounded_rect(
            Rect::new(rx, bar_y, rw * frac, 4.0),
            2.0,
            tint_col,
        );
    }
    if seek_h.hovered || state.music_scrub_frac.is_some() {
        d2d.fill_circle(rx + rw * frac, bar_hit_r.center_y(), 4.8, Color::white(0.98));
    }

    let ty = rect.bottom() - 38.0;
    if draw_icon_btn(
        d2d,
        hits,
        "home_prev",
        Rect::new(rx, ty, 26.0, 26.0),
        IconId::SkipBack,
        14.0,
        Color::white(0.82),
        Color::white(0.10),
        Some("Previous"),
        input,
    ) {
        smtc::media_key_and_refresh(rt, ui, "prev", &m.source_app_id, &m.title);
    }
    let pp_r = Rect::new(rx + 32.0, ty - 1.0, 28.0, 28.0);
    let pp_hit = hits.register("home_pp", pp_r, CursorKind::Pointer, None, input);
    d2d.fill_circle(
        pp_r.center_x(),
        pp_r.center_y(),
        14.0,
        if pp_hit.hovered {
            Color::white(0.98)
        } else {
            Color::white(0.90)
        },
    );
    d2d.draw_icon(
        if m.is_playing { IconId::Pause } else { IconId::Play },
        pp_r.inset(7.0, 7.0),
        Color::black(0.95),
        1.8,
        1.0,
    );
    if pp_hit.clicked {
        smtc::media_key_and_refresh(rt, ui, "playpause", &m.source_app_id, &m.title);
    }
    if draw_icon_btn(
        d2d,
        hits,
        "home_next",
        Rect::new(rx + 66.0, ty, 26.0, 26.0),
        IconId::SkipForward,
        14.0,
        Color::white(0.82),
        Color::white(0.10),
        Some("Next"),
        input,
    ) {
        smtc::media_key_and_refresh(rt, ui, "next", &m.source_app_id, &m.title);
    }
    if draw_pill_btn(
        d2d,
        hits,
        "home_lyrics_open",
        Rect::new(rect.right() - 64.0, ty + 2.0, 50.0, 22.0),
        "Lyrics",
        false,
        None,
        input,
    ) {
        act.switch_tab = Some(ActiveTab::Music);
    }
}

fn draw_tasks_preview_card(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    rect: Rect,
    accent: Color,
    is_id: bool,
    todos: &[TodoItem],
    store: &StoreManager,
    ui: &UiSender,
    input: &UiInput,
    act: &mut HomeAction,
) {
    let ch = hits.register("card_tasks", rect, CursorKind::Arrow, None, input);
    draw_frost_card(d2d, rect, ch.hovered, None);

    let open_items: Vec<(usize, &TodoItem)> =
        todos.iter().enumerate().filter(|(_, t)| !t.done).collect();
    d2d.draw_text(
        &format!("{} ({})", tr(is_id, "Tasks", "Tugas"), open_items.len()),
        Rect::new(rect.x + 14.0, rect.y + 12.0, 120.0, 18.0),
        &TextStyle::default().size(11.5).semibold().color(Color::white(0.86)),
    );
    if draw_icon_btn(
        d2d,
        hits,
        "home_tasks_plus",
        Rect::new(rect.right() - 34.0, rect.y + 10.0, 22.0, 22.0),
        IconId::Plus,
        12.5,
        Color::white(0.70),
        Color::white(0.10),
        Some(tr(is_id, "Manage Tasks", "Kelola Tugas")),
        input,
    ) {
        act.switch_tab = Some(ActiveTab::Desk);
    }

    if open_items.is_empty() {
        d2d.draw_text(
            tr(is_id, "All tasks completed.\nClick + to add.", "Semua tugas selesai.\nKlik + untuk tambah."),
            Rect::new(rect.x + 14.0, rect.y + 44.0, rect.w - 28.0, 50.0),
            &TextStyle::default().size(11.0).color(Color::white(0.38)),
        );
        return;
    }

    let mut y = rect.y + 36.0;
    for (orig_idx, item) in open_items.into_iter().take(4) {
        let row_r = Rect::new(rect.x + 10.0, y, rect.w - 20.0, 22.0);
        let rh = hits.register(
            format!("home_todo_{}", orig_idx),
            row_r,
            CursorKind::Pointer,
            None,
            input,
        );
        if rh.hovered {
            d2d.fill_rounded_rect(row_r, 6.0, Color::white(0.06));
        }
        let cx = row_r.x + 10.0;
        let cy = row_r.center_y();
        d2d.stroke_circle(
            cx,
            cy,
            6.0,
            1.25,
            if rh.hovered { accent } else { Color::white(0.35) },
        );
        d2d.draw_text(
            &item.label,
            Rect::new(row_r.x + 23.0, row_r.y, row_r.w - 26.0, row_r.h),
            &TextStyle::default()
                .size(11.0)
                .color(Color::white(0.90))
                .vcenter()
                .ellipsis(),
        );
        if rh.clicked {
            let mut next = todos.to_vec();
            if let Some(t) = next.get_mut(orig_idx) {
                t.done = true;
            }
            if let Ok(v) = serde_json::to_value(next) {
                store.set(Some(ui), "todos", v);
            }
        }
        y += 23.0;
    }
}

fn draw_status_card(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    rect: Rect,
    usage: &LiveUsage,
    battery: &BatteryState,
    particles: &mut ParticleBuffers,
    input: &UiInput,
) {
    let ch = hits.register("card_status", rect, CursorKind::Arrow, None, input);
    draw_frost_card(d2d, rect, ch.hovered, None);

    d2d.draw_text(
        "Status",
        Rect::new(rect.x + 14.0, rect.y + 12.0, 90.0, 18.0),
        &TextStyle::default().size(11.5).semibold().color(Color::white(0.86)),
    );
    if battery.supported {
        let pct = (battery.level * 100.0).round() as u32;
        let bcol = if pct <= 20 && !battery.charging {
            Color::rgb(255, 69, 58)
        } else if battery.charging {
            Color::rgb(52, 211, 153)
        } else {
            Color::white(0.55)
        };
        d2d.draw_text(
            &format!("{}%{}", pct, if battery.charging { " ⚡" } else { "" }),
            Rect::new(rect.right() - 68.0, rect.y + 12.0, 54.0, 18.0),
            &TextStyle::default().size(10.5).semibold().color(bcol).right(),
        );
    }

    let t = input.now_ms as f32 / 1000.0;
    let tick = input.now_ms / 33;

    let cpu_r = Rect::new(rect.x + 22.0, rect.y + 38.0, 56.0, 56.0);
    particles.draw_liquid_sphere(d2d, "status_cpu", cpu_r, usage.cpu, [56, 189, 248], t, tick);
    d2d.draw_text(
        &format!("CPU {:.0}%", usage.cpu),
        Rect::new(cpu_r.x - 6.0, cpu_r.bottom() + 6.0, 68.0, 16.0),
        &TextStyle::default()
            .size(10.5)
            .medium()
            .color(Color::white(0.74))
            .center(),
    );

    let ram_r = Rect::new(rect.right() - 78.0, rect.y + 38.0, 56.0, 56.0);
    particles.draw_liquid_sphere(d2d, "status_ram", ram_r, usage.mem, [52, 211, 153], t + 1.3, tick);
    d2d.draw_text(
        &format!("RAM {:.0}%", usage.mem),
        Rect::new(ram_r.x - 6.0, ram_r.bottom() + 6.0, 68.0, 16.0),
        &TextStyle::default()
            .size(10.5)
            .medium()
            .color(Color::white(0.74))
            .center(),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_ai_usage_card(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    rect: Rect,
    settings: &Settings,
    accent_rgb: [u8; 3],
    ai_limits: &[AiLimitItem],
    particles: &mut ParticleBuffers,
    input: &UiInput,
    act: &mut HomeAction,
) {
    let visible: Vec<&AiLimitItem> = ai_limits
        .iter()
        .filter(|l| l.installed && !settings.hidden_limits.iter().any(|h| h == &l.id))
        .take(3)
        .collect();

    let tooltip = if visible.is_empty() {
        "No local AI CLI detected (AGY / Codex / Claude)\nClick to open Settings".to_string()
    } else {
        let summary = visible
            .iter()
            .map(|item| format!("{}: {}", item.label, item.detail))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "{}\nHover ring luar/dalam: lihat persentase • Klik: refresh • Klik kanan: Settings",
            summary
        )
    };

    let ch = hits.register("card_ai", rect, CursorKind::Pointer, Some(tooltip), input);
    draw_frost_card(d2d, rect, ch.hovered, None);
    if ch.right_clicked {
        act.switch_tab = Some(ActiveTab::Settings);
    } else if ch.clicked {
        if visible.is_empty() {
            act.switch_tab = Some(ActiveTab::Settings);
        } else {
            act.refresh_ai_usage = true;
        }
    }

    if visible.is_empty() {
        let ring_r = Rect::new(rect.center_x() - 28.0, rect.y + 18.0, 56.0, 56.0);
        particles.draw_concentric_quota_ring(
            d2d,
            "ai_ring_default",
            ring_r,
            0.0,
            accent_rgb,
            false,
            false,
            None,
            1,
        );
        d2d.draw_icon(
            IconId::Sparkles,
            Rect::new(ring_r.center_x() - 8.0, ring_r.center_y() - 8.0, 16.0, 16.0),
            Color::white(0.45),
            1.8,
            1.0,
        );
        d2d.draw_text(
            "AI Usage",
            Rect::new(rect.x + 8.0, ring_r.bottom() + 8.0, rect.w - 16.0, 16.0),
            &TextStyle::default()
                .size(10.5)
                .semibold()
                .color(Color::white(0.86))
                .center()
                .ellipsis(),
        );
        d2d.draw_text(
            "Not detected",
            Rect::new(rect.x + 8.0, ring_r.bottom() + 24.0, rect.w - 16.0, 14.0),
            &TextStyle::default()
                .size(9.0)
                .color(Color::white(0.45))
                .center()
                .ellipsis(),
        );
        return;
    }

    let cell_w = ((rect.w - 20.0) / visible.len() as f32).clamp(68.0, 96.0);
    let total_cells_w = cell_w * visible.len() as f32;
    let mut x = rect.x + ((rect.w - total_cells_w) * 0.5).max(8.0);

    for item in visible {
        let cell = Rect::new(x, rect.y + 10.0, cell_w, rect.h - 20.0);
        let ring_size = 62.0f32;
        let ring_r = Rect::new(
            cell.center_x() - ring_size * 0.5,
            cell.y + 4.0,
            ring_size,
            ring_size,
        );

        let (logo_icon, base_outer_rgb, base_inner_rgb, short_name) = match item.provider.as_str() {
            "claude" => (
                IconId::LogoClaude,
                [234, 138, 60],  // warm terracotta/amber outer (weekly)
                [251, 191, 36],  // golden inner (5h)
                "Claude",
            ),
            "codex" => (
                IconId::LogoOpenAi,
                [16, 185, 129],  // emerald outer (weekly/30d)
                [56, 224, 172],  // mint inner (5h)
                "GPT",
            ),
            _ => (
                IconId::LogoAntigravity,
                [129, 140, 248], // indigo outer (weekly)
                [56, 189, 248],  // sky blue inner (5h)
                "AGY",
            ),
        };

        let outer_w = item.outer_window.as_ref();
        let inner_w = item.inner_window.as_ref();

        let outer_fill = outer_w
            .map(|w| w.ring_fill)
            .unwrap_or(item.ring_fill)
            .clamp(0.0, 1.0);
        let outer_warn = outer_w.map(|w| w.used_pct).unwrap_or(item.used_pct) >= 80.0;
        let outer_rgb = if outer_warn {
            [255, 95, 46]
        } else {
            base_outer_rgb
        };

        let inner_warn = inner_w.is_some_and(|w| w.used_pct >= 80.0);
        let inner_rgb = if inner_warn {
            [255, 95, 46]
        } else {
            base_inner_rgb
        };

        // Radial hover detection: distinguish hovering outer ring vs inner ring!
        let dx = input.mouse_x - ring_r.center_x();
        let dy = input.mouse_y - ring_r.center_y();
        let dist = (dx * dx + dy * dy).sqrt();
        let ring_hovered = dist <= ring_size * 0.52;
        let hover_inner = ring_hovered && inner_w.is_some() && dist < ring_size * 0.35;
        let hover_outer = ring_hovered && !hover_inner;

        let inner_param = inner_w.map(|w| (w.ring_fill.clamp(0.0, 1.0), inner_rgb, hover_inner, hover_outer));
        let hover_bits = if hover_inner {
            2u64
        } else if hover_outer {
            1u64
        } else {
            0u64
        };
        let inner_gen = inner_w.map(|w| (w.ring_fill * 100.0).round() as u64).unwrap_or(999);
        let gen = (outer_fill * 100.0).round() as u64
            + inner_gen * 1000
            + hover_bits * 1_000_000
            + if outer_warn { 10_000_000 } else { 0 }
            + if inner_warn { 20_000_000 } else { 0 };

        particles.draw_concentric_quota_ring(
            d2d,
            &format!("ai_cring_{}", item.id),
            ring_r,
            outer_fill,
            outer_rgb,
            hover_outer,
            hover_inner,
            inner_param,
            gen,
        );

        // Center content: provider logo at rest; swaps to hovered ring's percentage on hover!
        if hover_inner {
            if let Some(iw) = inner_w {
                let pct_txt = format!("{:.0}%", iw.remaining_pct);
                d2d.draw_text(
                    &pct_txt,
                    ring_r,
                    &TextStyle::default()
                        .size(11.0)
                        .bold()
                        .color(Color::rgb(inner_rgb[0], inner_rgb[1], inner_rgb[2]))
                        .center()
                        .vcenter(),
                );
            }
        } else if hover_outer {
            let pct_val = outer_w
                .map(|w| w.remaining_pct)
                .unwrap_or((100.0 - item.used_pct).clamp(0.0, 100.0));
            let pct_txt = format!("{:.0}%", pct_val);
            d2d.draw_text(
                &pct_txt,
                ring_r,
                &TextStyle::default()
                    .size(11.0)
                    .bold()
                    .color(Color::rgb(outer_rgb[0], outer_rgb[1], outer_rgb[2]))
                    .center()
                    .vcenter(),
            );
        } else {
            let icon_sz = if inner_w.is_some() { 15.0 } else { 18.0 };
            let logo_col = Color::rgb(base_inner_rgb[0], base_inner_rgb[1], base_inner_rgb[2]);
            d2d.draw_icon(
                logo_icon,
                Rect::new(
                    ring_r.center_x() - icon_sz * 0.5,
                    ring_r.center_y() - icon_sz * 0.5,
                    icon_sz,
                    icon_sz,
                ),
                logo_col,
                1.8,
                0.96,
            );
        }

        // Line 1 below ring: Provider name or hovered window title
        let top_lbl = if hover_inner {
            inner_w
                .map(|w| format!("{} {}", short_name, w.label))
                .unwrap_or_else(|| short_name.to_string())
        } else if hover_outer {
            outer_w
                .map(|w| format!("{} {}", short_name, w.label))
                .unwrap_or_else(|| short_name.to_string())
        } else {
            short_name.to_string()
        };
        d2d.draw_text(
            &top_lbl,
            Rect::new(cell.x, ring_r.bottom() + 6.0, cell.w, 16.0),
            &TextStyle::default()
                .size(10.0)
                .semibold()
                .color(Color::white(if ring_hovered { 0.96 } else { 0.86 }))
                .center()
                .ellipsis(),
        );

        // Line 2 below ring: plan windows at rest, or hovered window's exact reset countdown!
        let sub_lbl = if hover_inner {
            inner_w
                .map(|w| w.reset_label.replace("Resets in ", ""))
                .unwrap_or_default()
        } else if hover_outer {
            outer_w
                .map(|w| w.reset_label.replace("Resets in ", ""))
                .unwrap_or_else(|| item.reset_label.replace("Resets in ", ""))
        } else if !item.plan_label.is_empty() {
            item.plan_label.clone()
        } else {
            item.window.clone()
        };
        let sub_col = if hover_inner {
            Color::rgb(inner_rgb[0], inner_rgb[1], inner_rgb[2])
        } else if hover_outer {
            Color::rgb(outer_rgb[0], outer_rgb[1], outer_rgb[2])
        } else {
            Color::white(0.48)
        };
        d2d.draw_text(
            &sub_lbl,
            Rect::new(cell.x, ring_r.bottom() + 22.0, cell.w, 14.0),
            &TextStyle::default()
                .size(9.0)
                .color(sub_col)
                .center()
                .ellipsis(),
        );
        x += cell_w;
    }
}

fn draw_fallback_clock_card(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    rect: Rect,
    is_24h: bool,
    is_id: bool,
    input: &UiInput,
    act: &mut HomeAction,
) {
    let ch = hits.register("card_clock", rect, CursorKind::Pointer, None, input);
    draw_frost_card(d2d, rect, ch.hovered, None);
    if ch.clicked {
        act.switch_tab = Some(ActiveTab::Settings);
    }
    let now = Local::now();
    let t = crate::state::format_time_local(&now, is_24h);
    d2d.draw_text(
        &t,
        Rect::new(rect.x + 10.0, rect.y + 32.0, rect.w - 20.0, 38.0),
        &TextStyle::default()
            .size(if is_24h { 28.0 } else { 22.0 })
            .bold()
            .color(Color::white(0.95))
            .center()
            .vcenter()
            .nowrap(),
    );
    let d = format_date_localized(now.date_naive(), is_id);
    d2d.draw_text(
        &d,
        Rect::new(rect.x + 12.0, rect.y + 76.0, rect.w - 24.0, 18.0),
        &TextStyle::default()
            .size(10.5)
            .color(Color::white(0.55))
            .center()
            .ellipsis(),
    );
}

fn format_time_pref(epoch_ms: i64, is_24h: bool) -> String {
    crate::state::format_epoch_time(epoch_ms, is_24h)
}

fn format_rem_countdown(at_ms: i64, now_ms: i64) -> String {
    let diff_mins = ((at_ms - now_ms) as f64 / 60_000.0).ceil() as i64;
    if diff_mins <= 0 {
        return "REMINDER · NOW".to_string();
    }
    let h = diff_mins / 60;
    let m = diff_mins % 60;
    if h > 0 {
        if m > 0 {
            format!("REMINDER · IN {} H {} MIN", h, m)
        } else {
            format!("REMINDER · IN {} H", h)
        }
    } else {
        format!("REMINDER · IN {} MIN", diff_mins)
    }
}

fn parse_hhmm_parts(raw: &str) -> Option<(u32, u32)> {
    let clean = raw.trim().replace('.', ":");
    if let Some((h_s, m_s)) = clean.split_once(':') {
        let hh: u32 = h_s.trim().parse().ok()?;
        let mm: u32 = m_s.trim().parse().ok()?;
        if hh < 24 && mm < 60 {
            return Some((hh, mm));
        }
        return None;
    }
    let digits: String = clean.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 4 {
        let hh: u32 = digits[..2].parse().ok()?;
        let mm: u32 = digits[2..].parse().ok()?;
        if hh < 24 && mm < 60 {
            return Some((hh, mm));
        }
    } else if digits.len() == 3 {
        let hh: u32 = digits[..1].parse().ok()?;
        let mm: u32 = digits[1..].parse().ok()?;
        if hh < 24 && mm < 60 {
            return Some((hh, mm));
        }
    }
    None
}

fn schedule_hhmm(raw: &str) -> Option<i64> {
    let (hh, mm) = parse_hhmm_parts(raw)?;
    let now = Local::now();
    let today = now.date_naive();
    let cand = today
        .and_hms_opt(hh, mm, 0)
        .and_then(|ndt| Local.from_local_datetime(&ndt).single())?;
    let target = if cand.timestamp_millis() <= now.timestamp_millis() {
        (today + ChronoDur::days(1))
            .and_hms_opt(hh, mm, 0)
            .and_then(|ndt| Local.from_local_datetime(&ndt).single())
            .unwrap_or(cand)
    } else {
        cand
    };
    Some(target.timestamp_millis())
}

fn push_reminder(store: &StoreManager, ui: &UiSender, reminders: &[ReminderItem], at_ms: i64, msg: String) {
    let mut next = reminders.to_vec();
    next.push(ReminderItem {
        id: format!("rem{}", now_unix_ms()),
        at: at_ms,
        message: msg,
    });
    next.sort_by_key(|r| r.at);
    if let Ok(v) = serde_json::to_value(next) {
        store.set(Some(ui), "reminders", v);
    }
}

fn draw_white_pill_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    label: &str,
    enabled: bool,
    text_size: f32,
    input: &UiInput,
) -> bool {
    let h = hits.register(
        id,
        rect,
        if enabled { CursorKind::Pointer } else { CursorKind::Arrow },
        None,
        input,
    );
    let bg = if !enabled {
        Color::white(0.08)
    } else if h.hovered {
        Color::white(1.0)
    } else {
        Color::rgb(244, 244, 245)
    };
    let fg = if !enabled {
        Color::white(0.38)
    } else {
        Color::rgb(11, 11, 13)
    };
    let rad = rect.h * 0.5;
    d2d.fill_rounded_rect(rect, rad, bg);
    d2d.draw_text(
        label,
        rect,
        &TextStyle::default()
            .size(text_size)
            .bold()
            .color(fg)
            .center()
            .vcenter(),
    );
    enabled && h.clicked
}

/// Adaptive width for the Focus & Tasks tab (`min 488..720` when compact, expands cleanly for
/// longer to-dos or when the Focus / Reminder drawer is open).
pub fn target_desk_size(
    d2d: &mut D2dEngine,
    todos: &[TodoItem],
    state: &HomeTabState,
) -> (f32, f32) {
    let drawer_open = match state.desk_mode {
        DeskCardMode::Focus => state.focus_drawer_open,
        DeskCardMode::Reminder => state.rem_drawer_open,
    };
    let text_style = TextStyle::default().size(12.5).nowrap();
    let mut max_text_w = 0.0f32;
    for t in todos.iter().filter(|t| !t.done) {
        let (w, _) = d2d.measure_text(&t.label, 440.0, &text_style);
        if w > max_text_w {
            max_text_w = w;
        }
    }
    let typing = state.todo_input.text.trim();
    if !typing.is_empty() {
        let (w, _) = d2d.measure_text(typing, 440.0, &text_style);
        if w > max_text_w {
            max_text_w = w;
        }
    }
    let needed_tw = max_text_w + 52.0;
    let total_w = if drawer_open {
        let left_w = 464.0;
        let tw = needed_tw.clamp(208.0, 260.0);
        (14.0 + left_w + 18.0 + tw + 16.0).clamp(720.0, 772.0)
    } else {
        let left_w = 244.0;
        let tw = needed_tw.clamp(196.0, 428.0);
        14.0 + left_w + 18.0 + tw + 16.0
    };
    (total_w, 188.0)
}

/// Focus & Tasks full tab (`488..772 x 188`) matching DeskNotch Photos 2–7.
#[allow(clippy::too_many_arguments)]
pub fn draw_desk(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    settings: &Settings,
    custom_photo: &str,
    accent: Color,
    accent_rgb: [u8; 3],
    todos: &[TodoItem],
    reminders: &[ReminderItem],
    _focus_log: &[FocusLogEntry],
    focus_running: bool,
    focus_remaining_sec: u32,
    focus_total_sec: u32,
    companion_sleeping: bool,
    state: &mut HomeTabState,
    comp_renderer: &mut CompanionRenderer,
    comp_state: &mut CompanionState,
    particles: &mut ParticleBuffers,
    store: &StoreManager,
    ui: &UiSender,
    input: &UiInput,
) -> HomeAction {
    let mut act = HomeAction::default();
    let y = notch_rect.y + 40.0;
    let h = 136.0;

    let drawer_open = match state.desk_mode {
        DeskCardMode::Focus => state.focus_drawer_open,
        DeskCardMode::Reminder => state.rem_drawer_open,
    };
    let target_w = if drawer_open { 464.0 } else { 244.0 };
    if (state.card_w_anim - target_w).abs() < 0.5 {
        state.card_w_anim = target_w;
    } else {
        let f = (1.0 - (-18.0 * input.dt).exp()).clamp(0.12, 1.0);
        state.card_w_anim += (target_w - state.card_w_anim) * f;
    }

    let timer_active = focus_running || focus_remaining_sec < focus_total_sec;

    // Left Companion Focus/Reminder frost card
    let left = Rect::new(notch_rect.x + 14.0, y, state.card_w_anim, h);
    draw_frost_card(d2d, left, false, None);
    let comp_r = Rect::new(left.x + 12.0, left.y + 18.0, 84.0, 100.0);
    d2d.push_rounded_clip(left, 24.0);
    d2d.fill_radial_glow(
        comp_r.center_x(),
        left.center_y(),
        68.0,
        66.0,
        Color::white(0.085),
        Color::white(0.0),
    );
    if state.desk_mode == DeskCardMode::Focus && timer_active {
        let prog = if focus_total_sec > 0 {
            let p = (1.0 - (focus_remaining_sec as f32 / focus_total_sec as f32)).clamp(0.0, 1.0);
            if focus_running && p < 0.015 { 0.015 } else { p }
        } else {
            0.0
        };
        let ring_r = Rect::new(comp_r.center_x() - 50.0, comp_r.center_y() - 50.0, 100.0, 100.0);
        let tick = if focus_running {
            input.now_ms / 16
        } else {
            (focus_remaining_sec as u64).saturating_mul(100) + 1
        };
        particles.draw_focus_ring(
            d2d,
            "desk_focus_ring",
            ring_r,
            prog,
            accent_rgb,
            input.now_ms as f32 / 1000.0,
            focus_running,
            tick,
        );
    }
    d2d.pop_layer();

    comp_state.mood = if state.desk_mode == DeskCardMode::Focus && focus_running {
        CompanionMood::Focus
    } else if companion_sleeping || settings.companion_mode == "sleep" {
        CompanionMood::Sleep
    } else {
        CompanionMood::Idle
    };
    let comp_clicked = comp_renderer.draw(
        d2d,
        hits,
        "desk_comp",
        comp_r,
        68.0,
        &settings.avatar,
        settings.accent_hex(),
        custom_photo,
        comp_state,
        input,
    );
    if comp_clicked {
        act.woke_companion = true;
    }
    CompanionRenderer::cycle_avatar_on_click(comp_clicked, settings, custom_photo, store, ui);

    let cx = left.x + 108.0;
    let pill_w = if state.desk_mode == DeskCardMode::Reminder && drawer_open {
        118.0
    } else {
        122.0
    };
    let pill_r = Rect::new(cx, left.y + 14.0, pill_w, 20.0);
    let pill_lbl = match state.desk_mode {
        DeskCardMode::Focus => "FOCUS",
        DeskCardMode::Reminder => "REMINDER",
    };
    if draw_white_pill_btn(
        d2d,
        hits,
        "desk_mode_toggle",
        pill_r,
        pill_lbl,
        true,
        9.5,
        input,
    ) {
        state.desk_mode = match state.desk_mode {
            DeskCardMode::Focus => DeskCardMode::Reminder,
            DeskCardMode::Reminder => DeskCardMode::Focus,
        };
        state.focus_drawer_open = false;
        state.rem_drawer_open = false;
        state.time_picker_open = false;
    }

    if state.desk_last_mode != state.desk_mode {
        state.desk_last_mode = state.desk_mode;
        state.desk_mode_anim = 0.0;
    }
    state.desk_mode_anim = (state.desk_mode_anim + input.dt * 5.8).min(1.0);
    let desk_ease = 1.0 - (1.0 - state.desk_mode_anim).powi(3);
    let pushed_desk_mode = d2d.push_opacity_layer(
        Rect::new(cx - 2.0, left.y + 38.0, left.w - 106.0, left.h - 44.0),
        desk_ease.max(0.04),
    );

    match state.desk_mode {
        DeskCardMode::Focus => {
            let mm = focus_remaining_sec / 60;
            let ss = focus_remaining_sec % 60;
            let t_str = format!("{}:{:02}", mm, ss);
            let t_style = TextStyle::default()
                .size(25.0)
                .bold()
                .color(if timer_active { accent } else { Color::white(0.96) })
                .vcenter()
                .nowrap();
            let (tw, _) = d2d.measure_text(&t_str, 120.0, &t_style);
            let time_r = Rect::new(cx, left.y + 42.0, (tw + 26.0).min(126.0), 34.0);
            let th = hits.register(
                "desk_focus_time_click",
                time_r,
                CursorKind::Pointer,
                Some("Set focus duration".to_string()),
                input,
            );
            d2d.draw_text(&t_str, time_r, &t_style);
            let chev_r = Rect::new(cx + tw + 6.0, time_r.center_y() - 6.0, 12.0, 12.0);
            d2d.draw_icon(
                if state.focus_drawer_open {
                    IconId::ChevronLeft
                } else {
                    IconId::ChevronRight
                },
                chev_r,
                Color::white(if th.hovered { 0.90 } else { 0.45 }),
                2.0,
                1.0,
            );
            if th.clicked {
                state.focus_drawer_open = !state.focus_drawer_open;
            }

            let by = left.y + 88.0;
            if draw_white_pill_btn(
                d2d,
                hits,
                "desk_focus_start",
                Rect::new(cx, by, 66.0, 26.0),
                if focus_running { "Pause" } else { "Start" },
                true,
                11.5,
                input,
            ) {
                act.toggle_focus = true;
                if !focus_running {
                    state.focus_drawer_open = false;
                }
            }
            if (focus_running || focus_remaining_sec != focus_total_sec)
                && draw_icon_btn(
                    d2d,
                    hits,
                    "desk_focus_reset",
                    Rect::new(cx + 72.0, by, 26.0, 26.0),
                    IconId::Refresh,
                    12.5,
                    Color::white(0.70),
                    Color::white(0.10),
                    Some("Reset timer"),
                    input,
                )
            {
                act.reset_focus = true;
            }

            // Expanded LENGTH drawer (Photo 3)
            if state.focus_drawer_open && left.w > 360.0 {
                let div_x = left.x + 238.0;
                d2d.draw_line(
                    div_x,
                    left.y + 12.0,
                    div_x,
                    left.bottom() - 12.0,
                    1.0,
                    Color::white(0.08),
                );
                let dx = div_x + 12.0;
                d2d.draw_text(
                    "LENGTH",
                    Rect::new(dx, left.y + 13.0, 120.0, 14.0),
                    &TextStyle::default()
                        .size(9.0)
                        .bold()
                        .color(Color::white(0.42)),
                );

                let presets_rows = [[1u32, 2, 5, 10, 15], [20, 25, 30, 45, 60]];
                for (ri, row) in presets_rows.iter().enumerate() {
                    let py = left.y + 30.0 + ri as f32 * 26.0;
                    for (ci, &mins) in row.iter().enumerate() {
                        let px = dx + ci as f32 * 40.5;
                        let pr = Rect::new(px, py, 36.0, 22.0);
                        let active = focus_total_sec == mins * 60;
                        let ph = hits.register(
                            format!("desk_len_p_{}", mins),
                            pr,
                            CursorKind::Pointer,
                            None,
                            input,
                        );
                        let bg = if active {
                            Color::rgb(244, 244, 245)
                        } else if ph.hovered {
                            Color::white(0.14)
                        } else {
                            Color::white(0.08)
                        };
                        let fg = if active {
                            Color::rgb(11, 11, 13)
                        } else {
                            Color::white(0.78)
                        };
                        d2d.fill_rounded_rect(pr, 11.0, bg);
                        d2d.draw_text(
                            &mins.to_string(),
                            pr,
                            &TextStyle::default()
                                .size(11.0)
                                .bold()
                                .color(fg)
                                .center()
                                .vcenter(),
                        );
                        if ph.clicked {
                            act.set_focus_seconds = Some(mins * 60);
                        }
                    }
                }

                // Custom min : sec + Set row
                let iy = left.y + 92.0;
                let num_box_style = TextInputStyle {
                    bg: Color::white(0.075),
                    hover_bg: Color::white(0.10),
                    focus_bg: Color::white(0.12),
                    border: Color::white(0.06),
                    focus_border: Color::white(0.28),
                    radius: 8.0,
                    pad_left: 6.0,
                    pad_right: 6.0,
                };
                let num_text_style = TextStyle::default()
                    .size(11.5)
                    .color(Color::white(0.92))
                    .center()
                    .vcenter()
                    .nowrap();

                let ma = state.min_input.draw_styled(
                    d2d,
                    hits,
                    "desk_custom_min",
                    Rect::new(dx, iy, 48.0, 26.0),
                    "min",
                    false,
                    Some(num_text_style.clone()),
                    &num_box_style,
                    input,
                );
                if ma.changed {
                    state.min_input.text.retain(|c| c.is_ascii_digit());
                    if state.min_input.text.len() > 3 {
                        state.min_input.text.truncate(3);
                    }
                    state.min_input.cursor = state.min_input.cursor.min(state.min_input.text.len());
                }

                d2d.draw_text(
                    ":",
                    Rect::new(dx + 49.0, iy, 10.0, 26.0),
                    &TextStyle::default()
                        .size(12.0)
                        .bold()
                        .color(Color::white(0.45))
                        .center()
                        .vcenter(),
                );

                let sa = state.sec_input.draw_styled(
                    d2d,
                    hits,
                    "desk_custom_sec",
                    Rect::new(dx + 60.0, iy, 48.0, 26.0),
                    "sec",
                    false,
                    Some(num_text_style),
                    &num_box_style,
                    input,
                );
                if sa.changed {
                    state.sec_input.text.retain(|c| c.is_ascii_digit());
                    if state.sec_input.text.len() > 2 {
                        state.sec_input.text.truncate(2);
                    }
                    state.sec_input.cursor = state.sec_input.cursor.min(state.sec_input.text.len());
                }

                let m_val: u32 = state.min_input.text.parse().unwrap_or(0);
                let s_val: u32 = state.sec_input.text.parse().unwrap_or(0);
                let custom_total = m_val.saturating_mul(60).saturating_add(s_val.min(59));
                let can_set = custom_total > 0;
                let set_clicked = draw_white_pill_btn(
                    d2d,
                    hits,
                    "desk_len_set",
                    Rect::new(left.right() - 62.0, iy, 50.0, 26.0),
                    "Set",
                    can_set,
                    11.0,
                    input,
                );
                if (set_clicked || ((ma.submitted || sa.submitted) && can_set)) && can_set {
                    act.set_focus_seconds = Some(custom_total.clamp(1, 10_800));
                    state.min_input.clear();
                    state.sec_input.clear();
                    state.focus_drawer_open = false;
                }
            }
        }

        DeskCardMode::Reminder => {
            let now_ms = now_unix_ms();
            let mut sorted_rems: Vec<&ReminderItem> =
                reminders.iter().filter(|r| !r.id.starts_with("cal")).collect();
            sorted_rems.sort_by_key(|r| r.at);

            if !state.rem_drawer_open {
                // Collapsed Reminder View (Photos 4 & 6)
                let sum_r = Rect::new(cx, left.y + 40.0, 130.0, 84.0);
                let sh = hits.register(
                    "desk_rem_open_drawer",
                    sum_r,
                    CursorKind::Pointer,
                    Some("Set reminder".to_string()),
                    input,
                );
                if let Some(first) = sorted_rems.first() {
                    let hdr = format_rem_countdown(first.at, now_ms);
                    d2d.draw_text(
                        &hdr,
                        Rect::new(cx, left.y + 42.0, 128.0, 24.0),
                        &TextStyle::default()
                            .size(9.0)
                            .bold()
                            .color(if first.at <= now_ms {
                                Color::rgb(251, 191, 36)
                            } else {
                                Color::white(0.45)
                            }),
                    );
                    d2d.draw_text(
                        &format_time_pref(first.at, settings.is_24h()),
                        Rect::new(cx, left.y + 66.0, 128.0, 28.0),
                        &TextStyle::default()
                            .size(21.0)
                            .bold()
                            .color(Color::white(0.96))
                            .vcenter()
                            .nowrap(),
                    );
                    let sub_msg = if !first.message.trim().is_empty() {
                        first.message.clone()
                    } else if sorted_rems.len() > 1 {
                        format!("+{} more", sorted_rems.len() - 1)
                    } else {
                        "No message".to_string()
                    };
                    d2d.draw_text(
                        &sub_msg,
                        Rect::new(cx, left.y + 98.0, 128.0, 20.0),
                        &TextStyle::default()
                            .size(11.5)
                            .color(Color::white(0.58))
                            .ellipsis(),
                    );
                } else {
                    d2d.draw_text(
                        "REMINDER",
                        Rect::new(cx, left.y + 44.0, 128.0, 14.0),
                        &TextStyle::default()
                            .size(9.0)
                            .bold()
                            .color(Color::white(0.42)),
                    );
                    d2d.draw_icon(
                        IconId::Bell,
                        Rect::new(cx, left.y + 68.0, 14.0, 14.0),
                        accent,
                        2.0,
                        1.0,
                    );
                    d2d.draw_text(
                        "Tap to set a\nreminder",
                        Rect::new(cx + 21.0, left.y + 62.0, 108.0, 36.0),
                        &TextStyle::default()
                            .size(11.5)
                            .color(Color::white(if sh.hovered { 0.85 } else { 0.50 }))
                            .line_height(15.0),
                    );
                }
                if sh.clicked {
                    state.rem_drawer_open = true;
                    if state.rem_time_input.text.trim().is_empty() {
                        let def_t = (Local::now() + ChronoDur::minutes(10))
                            .format("%H:%M")
                            .to_string();
                        state.rem_time_input.set_text(def_t);
                    }
                }
            } else if left.w > 430.0 {
                // Expanded Reminder List + Form (Photos 5 & 7)
                let hdr_lbl = if sorted_rems.is_empty() {
                    "REMINDERS".to_string()
                } else {
                    format!("REMINDERS · {}", sorted_rems.len())
                };
                d2d.draw_text(
                    &hdr_lbl,
                    Rect::new(cx, left.y + 41.0, 110.0, 14.0),
                    &TextStyle::default()
                        .size(9.0)
                        .bold()
                        .color(Color::white(0.42)),
                );
                if draw_icon_btn(
                    d2d,
                    hits,
                    "desk_rem_collapse",
                    Rect::new(left.x + 216.0, left.y + 39.0, 18.0, 18.0),
                    IconId::ChevronLeft,
                    11.0,
                    Color::white(0.55),
                    Color::white(0.08),
                    Some("Close reminder panel"),
                    input,
                ) {
                    state.rem_drawer_open = false;
                    state.time_picker_open = false;
                }

                let list_area = Rect::new(cx, left.y + 58.0, 128.0, 68.0);
                if sorted_rems.is_empty() {
                    d2d.draw_text(
                        "None yet. Pick a time\non the right.",
                        list_area,
                        &TextStyle::default()
                            .size(11.0)
                            .color(Color::white(0.42))
                            .line_height(14.5),
                    );
                } else {
                    let row_h = 30.0;
                    state
                        .rem_list_scroll
                        .update_bounds(list_area.h, sorted_rems.len() as f32 * row_h, input);
                    state.rem_list_scroll.handle_wheel(list_area, false, input);
                    d2d.push_clip_rect(list_area);
                    let mut ry = list_area.y - state.rem_list_scroll.offset;
                    for (idx, rem) in sorted_rems.iter().enumerate() {
                        let rr = Rect::new(list_area.x, ry, list_area.w - 4.0, row_h - 2.0);
                        if rr.bottom() >= list_area.y && rr.y <= list_area.bottom() {
                            let row_hovered = input.mouse_inside
                                && list_area.contains(input.mouse_x, input.mouse_y)
                                && rr.contains(input.mouse_x, input.mouse_y);
                            let t_lbl = if rem.at <= now_ms {
                                format!("Now · {}", format_time_pref(rem.at, settings.is_24h()))
                            } else {
                                format_time_pref(rem.at, settings.is_24h())
                            };
                            d2d.draw_text(
                                &t_lbl,
                                Rect::new(rr.x, rr.y, rr.w - 18.0, 15.0),
                                &TextStyle::default()
                                    .size(11.0)
                                    .bold()
                                    .color(if rem.at <= now_ms {
                                        accent
                                    } else {
                                        Color::white(0.94)
                                    })
                                    .ellipsis(),
                            );
                            if !rem.message.is_empty() {
                                d2d.draw_text(
                                    &rem.message,
                                    Rect::new(rr.x, rr.y + 14.0, rr.w - 18.0, 14.0),
                                    &TextStyle::default()
                                        .size(10.0)
                                        .color(Color::white(0.55))
                                        .ellipsis(),
                                );
                            }
                            let del_r = Rect::new(rr.right() - 16.0, rr.y + 2.0, 16.0, 16.0);
                            if row_hovered
                                && draw_icon_btn(
                                    d2d,
                                    hits,
                                    &format!("desk_rem_del_{}", idx),
                                    del_r,
                                    IconId::Close,
                                    10.0,
                                    Color::white(0.55),
                                    Color::white(0.10),
                                    Some("Delete reminder"),
                                    input,
                                )
                            {
                                let next: Vec<ReminderItem> = reminders
                                    .iter()
                                    .filter(|r| r.id != rem.id)
                                    .cloned()
                                    .collect();
                                if let Ok(v) = serde_json::to_value(next) {
                                    store.set(Some(ui), "reminders", v);
                                }
                            }
                        }
                        ry += row_h;
                    }
                    d2d.pop_clip_rect();
                }

                // Right NEW REMINDER form
                let div_x = left.x + 238.0;
                d2d.draw_line(
                    div_x,
                    left.y + 12.0,
                    div_x,
                    left.bottom() - 12.0,
                    1.0,
                    Color::white(0.08),
                );
                let dx = div_x + 12.0;
                let dw = left.right() - dx - 12.0;
                d2d.draw_text(
                    "NEW REMINDER",
                    Rect::new(dx, left.y + 13.0, dw, 14.0),
                    &TextStyle::default()
                        .size(9.0)
                        .bold()
                        .color(Color::white(0.42)),
                );

                let f_style = TextInputStyle {
                    bg: Color::white(0.075),
                    hover_bg: Color::white(0.10),
                    focus_bg: Color::white(0.12),
                    border: Color::white(0.05),
                    focus_border: Color::white(0.28),
                    radius: 8.0,
                    pad_left: 9.0,
                    pad_right: 24.0,
                };
                let time_r = Rect::new(dx, left.y + 30.0, dw - 54.0, 26.0);
                state.tp_anchor = time_r;
                let ta = state.rem_time_input.draw_styled(
                    d2d,
                    hits,
                    "desk_rem_time",
                    time_r,
                    "07:38",
                    false,
                    Some(
                        TextStyle::default()
                            .size(12.0)
                            .semibold()
                            .color(Color::white(0.95))
                            .vcenter()
                            .nowrap(),
                    ),
                    &f_style,
                    input,
                );
                if ta.changed {
                    let clean: String = state
                        .rem_time_input
                        .text
                        .chars()
                        .filter(|c| c.is_ascii_digit() || *c == ':' || *c == '.')
                        .take(5)
                        .collect();
                    if clean != state.rem_time_input.text {
                        state.rem_time_input.set_text(clean);
                    }
                    state.rem_time_input.scroll_x = 0.0;
                }
                let clk_r = Rect::new(time_r.right() - 22.0, time_r.y + 2.0, 20.0, 22.0);
                if draw_icon_btn(
                    d2d,
                    hits,
                    "desk_rem_clock_pick",
                    clk_r,
                    IconId::Clock,
                    12.5,
                    if state.time_picker_open {
                        Color::white(0.98)
                    } else {
                        Color::white(0.60)
                    },
                    Color::white(0.12),
                    Some("Pick time"),
                    input,
                ) {
                    state.time_picker_open = !state.time_picker_open;
                    if state.time_picker_open {
                        let (sh, sm) = parse_hhmm_parts(&state.rem_time_input.text).unwrap_or((7, 0));
                        state.tp_hr_scroll.target = (sh as f32 * 24.0 - 60.0).max(0.0);
                        state.tp_min_scroll.target = (sm as f32 * 24.0 - 60.0).max(0.0);
                    }
                }

                let parsed_at = schedule_hhmm(&state.rem_time_input.text);
                let set_rem_clicked = draw_white_pill_btn(
                    d2d,
                    hits,
                    "desk_rem_set",
                    Rect::new(left.right() - 58.0, left.y + 30.0, 46.0, 26.0),
                    "Set",
                    parsed_at.is_some(),
                    11.0,
                    input,
                );

                let msg_style = TextInputStyle {
                    pad_right: 9.0,
                    ..f_style
                };
                let ma = state.rem_msg_input.draw_styled(
                    d2d,
                    hits,
                    "desk_rem_msg",
                    Rect::new(dx, left.y + 62.0, dw, 26.0),
                    "Message (optional)",
                    false,
                    Some(
                        TextStyle::default()
                            .size(11.5)
                            .color(Color::white(0.90))
                            .vcenter()
                            .nowrap(),
                    ),
                    &msg_style,
                    input,
                );

                if (set_rem_clicked || ta.submitted || ma.submitted) && parsed_at.is_some() {
                    if let Some(at_ms) = parsed_at {
                        let msg = state.rem_msg_input.text.trim().to_string();
                        push_reminder(store, ui, reminders, at_ms, msg);
                        state.rem_msg_input.clear();
                        state.time_picker_open = false;
                        state.rem_drawer_open = false;
                    }
                }

                let py = left.y + 94.0;
                let pw = (dw - 10.0) / 3.0;
                for (pi, (lbl, add_ms)) in [
                    ("10 min", 600_000i64),
                    ("30 min", 1_800_000),
                    ("1 hour", 3_600_000),
                ]
                .iter()
                .enumerate()
                {
                    let pr = Rect::new(dx + pi as f32 * (pw + 5.0), py, pw, 24.0);
                    let ph = hits.register(
                        format!("desk_rem_preset_{}", pi),
                        pr,
                        CursorKind::Pointer,
                        None,
                        input,
                    );
                    d2d.fill_rounded_rect(
                        pr,
                        12.0,
                        Color::white(if ph.hovered { 0.14 } else { 0.08 }),
                    );
                    d2d.draw_text(
                        lbl,
                        pr,
                        &TextStyle::default()
                            .size(10.5)
                            .semibold()
                            .color(Color::white(0.78))
                            .center()
                            .vcenter(),
                    );
                    if ph.clicked {
                        let msg = state.rem_msg_input.text.trim().to_string();
                        push_reminder(store, ui, reminders, now_ms + *add_ms, msg);
                        state.rem_msg_input.clear();
                        state.time_picker_open = false;
                        state.rem_drawer_open = false;
                    }
                }
            }
        }
    }
    if pushed_desk_mode {
        d2d.pop_layer();
    }

    // Right minimalist Tasks column directly on #0b0b0d (Photos 2-7)
    let tx = left.right() + 18.0;
    let tw = (notch_rect.right() - tx - 16.0).max(160.0);

    let open_items: Vec<(usize, &TodoItem)> =
        todos.iter().enumerate().filter(|(_, t)| !t.done).collect();
    let done_count = todos.len().saturating_sub(open_items.len());

    // Add task line
    let inp_row = Rect::new(tx, y + 2.0, tw, 30.0);
    d2d.draw_icon(
        IconId::Plus,
        Rect::new(inp_row.x, inp_row.center_y() - 6.5, 13.0, 13.0),
        Color::white(0.38),
        2.0,
        1.0,
    );
    let ta = state.todo_input.draw_styled(
        d2d,
        hits,
        "desk_add_todo",
        Rect::new(inp_row.x + 20.0, inp_row.y, (tw - 46.0).max(60.0), inp_row.h),
        tr(settings.is_id(), "What needs doing", "Apa yang perlu dikerjakan"),
        false,
        Some(
            TextStyle::default()
                .size(12.5)
                .color(Color::white(0.92))
                .vcenter()
                .nowrap(),
        ),
        &TextInputStyle::borderless(),
        input,
    );
    if !open_items.is_empty() {
        d2d.draw_text(
            &open_items.len().to_string(),
            Rect::new(inp_row.right() - 24.0, inp_row.y, 24.0, inp_row.h),
            &TextStyle::default()
                .size(11.0)
                .color(Color::white(0.35))
                .right()
                .vcenter(),
        );
    }
    d2d.draw_line(
        inp_row.x,
        inp_row.bottom() + 1.0,
        inp_row.right(),
        inp_row.bottom() + 1.0,
        1.0,
        Color::white(if state.todo_input.focused { 0.38 } else { 0.09 }),
    );
    if ta.submitted && !state.todo_input.text.trim().is_empty() {
        let mut next = todos.to_vec();
        next.push(TodoItem {
            id: format!("t{}", now_unix_ms()),
            label: state.todo_input.text.trim().to_string(),
            done: false,
        });
        state.todo_input.clear();
        if let Ok(v) = serde_json::to_value(next) {
            store.set(Some(ui), "todos", v);
        }
    }

    let footer_h = if done_count > 0 { 28.0 } else { 0.0 };
    let list_r = Rect::new(
        tx,
        inp_row.bottom() + 6.0,
        tw,
        (notch_rect.bottom() - inp_row.bottom() - 16.0 - footer_h).max(28.0),
    );
    let content_h = open_items.len() as f32 * 28.0;
    state.todo_scroll.update_bounds(list_r.h, content_h, input);
    state.todo_scroll.handle_wheel(list_r, false, input);

    d2d.push_clip_rect(list_r);
    let mut ty = list_r.y - state.todo_scroll.offset;
    for (orig_idx, item) in open_items {
        let row = Rect::new(list_r.x, ty, list_r.w - 6.0, 26.0);
        if row.bottom() >= list_r.y && row.y <= list_r.bottom() {
            let rh = hits.register(
                format!("desk_todo_row_{}", orig_idx),
                row,
                CursorKind::Pointer,
                None,
                input,
            );
            d2d.stroke_circle(
                row.x + 7.5,
                row.center_y(),
                7.0,
                1.3,
                if rh.hovered { accent } else { Color::white(0.32) },
            );
            d2d.draw_text(
                &item.label,
                Rect::new(row.x + 24.0, row.y, row.w - 28.0, row.h),
                &TextStyle::default()
                    .size(12.5)
                    .color(Color::white(if rh.hovered { 0.98 } else { 0.88 }))
                    .vcenter()
                    .ellipsis(),
            );
            if rh.clicked {
                let mut next = todos.to_vec();
                if let Some(t) = next.get_mut(orig_idx) {
                    t.done = true;
                }
                if let Ok(v) = serde_json::to_value(next) {
                    store.set(Some(ui), "todos", v);
                }
            }
        }
        ty += 28.0;
    }
    d2d.pop_clip_rect();
    state.todo_scroll.draw_v_bar(d2d, list_r, input);

    if done_count > 0 {
        let fy = notch_rect.bottom() - 34.0;
        d2d.draw_line(tx, fy, tx + tw, fy, 1.0, Color::white(0.07));
        let done_lbl = format!("{} done", done_count);
        let done_st = TextStyle::default().size(11.0).color(Color::white(0.38)).vcenter();
        let (dw, _) = d2d.measure_text(&done_lbl, 80.0, &done_st);
        d2d.draw_text(&done_lbl, Rect::new(tx, fy + 4.0, dw + 4.0, 22.0), &done_st);

        let clr_r = Rect::new(tx + dw + 14.0, fy + 4.0, 38.0, 22.0);
        let ch = hits.register("desk_clear_done", clr_r, CursorKind::Pointer, None, input);
        d2d.draw_text(
            "clear",
            clr_r,
            &TextStyle::default()
                .size(11.0)
                .color(Color::white(if ch.hovered { 0.92 } else { 0.45 }))
                .vcenter(),
        );
        if ch.clicked {
            let next: Vec<TodoItem> = todos.iter().filter(|t| !t.done).cloned().collect();
            if let Ok(v) = serde_json::to_value(next) {
                store.set(Some(ui), "todos", v);
            }
        }
    }

    act
}

/// Floating HH | MM time-picker popover drawn outside notch clip (Photo 7).
pub fn draw_desk_time_picker(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    state: &mut HomeTabState,
    input: &UiInput,
) {
    if state.desk_mode != DeskCardMode::Reminder
        || !state.rem_drawer_open
        || !state.time_picker_open
        || state.tp_anchor.w <= 0.0
    {
        return;
    }

    let pop = Rect::new(state.tp_anchor.x, state.tp_anchor.bottom() + 4.0, 114.0, 168.0);
    hits.add_shell_rect(pop);
    let _bg_hit = hits.register("desk_tp_bg", pop, CursorKind::Arrow, None, input);
    d2d.fill_rounded_rect(pop, 8.0, Color::rgb(42, 42, 48));
    d2d.stroke_rounded_rect(pop, 8.0, 1.0, Color::white(0.18));

    let (mut sel_h, mut sel_m) = parse_hhmm_parts(&state.rem_time_input.text).unwrap_or((7, 0));

    let hr_col = Rect::new(pop.x + 6.0, pop.y + 6.0, 48.0, pop.h - 12.0);
    let min_col = Rect::new(hr_col.right() + 6.0, pop.y + 6.0, 48.0, pop.h - 12.0);
    let item_h = 24.0;

    state.tp_hr_scroll.update_bounds(hr_col.h, 24.0 * item_h, input);
    state.tp_hr_scroll.handle_wheel(hr_col, false, input);
    d2d.push_clip_rect(hr_col);
    for h in 0..24u32 {
        let rr = Rect::new(
            hr_col.x,
            hr_col.y + h as f32 * item_h - state.tp_hr_scroll.offset,
            hr_col.w,
            item_h - 2.0,
        );
        if rr.bottom() < hr_col.y || rr.y > hr_col.bottom() {
            continue;
        }
        let rh = hits.register(format!("desk_tp_h_{}", h), rr, CursorKind::Pointer, None, input);
        let selected = h == sel_h;
        if selected {
            d2d.fill_rounded_rect(rr, 4.0, Color::rgb(147, 197, 253));
        } else if rh.hovered {
            d2d.fill_rounded_rect(rr, 4.0, Color::white(0.10));
        }
        d2d.draw_text(
            &format!("{:02}", h),
            rr,
            &TextStyle::default()
                .size(12.0)
                .bold()
                .color(if selected {
                    Color::rgb(11, 11, 13)
                } else {
                    Color::white(0.88)
                })
                .center()
                .vcenter(),
        );
        if rh.clicked {
            sel_h = h;
            state.rem_time_input.set_text(format!("{:02}:{:02}", sel_h, sel_m));
        }
    }
    d2d.pop_clip_rect();

    state.tp_min_scroll.update_bounds(min_col.h, 60.0 * item_h, input);
    state.tp_min_scroll.handle_wheel(min_col, false, input);
    d2d.push_clip_rect(min_col);
    for m in 0..60u32 {
        let rr = Rect::new(
            min_col.x,
            min_col.y + m as f32 * item_h - state.tp_min_scroll.offset,
            min_col.w,
            item_h - 2.0,
        );
        if rr.bottom() < min_col.y || rr.y > min_col.bottom() {
            continue;
        }
        let rh = hits.register(format!("desk_tp_m_{}", m), rr, CursorKind::Pointer, None, input);
        let selected = m == sel_m;
        if selected {
            d2d.fill_rounded_rect(rr, 4.0, Color::rgb(228, 228, 231));
        } else if rh.hovered {
            d2d.fill_rounded_rect(rr, 4.0, Color::white(0.10));
        }
        d2d.draw_text(
            &format!("{:02}", m),
            rr,
            &TextStyle::default()
                .size(12.0)
                .semibold()
                .color(if selected {
                    Color::rgb(11, 11, 13)
                } else {
                    Color::white(0.88)
                })
                .center()
                .vcenter(),
        );
        if rh.clicked {
            sel_m = m;
            state.rem_time_input.set_text(format!("{:02}:{:02}", sel_h, sel_m));
        }
    }
    d2d.pop_clip_rect();

    // Close picker when user clicks outside popover and not directly on the clock icon
    if input.left_pressed
        && !pop.contains(input.mouse_x, input.mouse_y)
        && !state.tp_anchor.contains(input.mouse_x, input.mouse_y)
    {
        state.time_picker_open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{format_short_date, indonesian_greeting};
    use chrono::NaiveDate;

    #[test]
    fn indonesian_greeting_covers_all_24_hours() {
        for h in 0..5 {
            assert_eq!(indonesian_greeting(h), "Good evening", "hour {}", h);
        }
        for h in 5..12 {
            assert_eq!(indonesian_greeting(h), "Good morning", "hour {}", h);
        }
        for h in 12..18 {
            assert_eq!(indonesian_greeting(h), "Good afternoon", "hour {}", h);
        }
        for h in 18..24 {
            assert_eq!(indonesian_greeting(h), "Good evening", "hour {}", h);
        }
    }

    #[test]
    fn format_short_date_localizes_cleanly_without_mixing_languages() {
        let sun = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        assert_eq!(format_short_date(sun, true), "Min, 13 Des 2026");
        assert_eq!(format_short_date(sun, false), "Sun, Dec 13, 2026");

        let aug = NaiveDate::from_ymd_opt(2026, 8, 17).unwrap();
        assert_eq!(format_short_date(aug, true), "Sen, 17 Agu 2026");
        assert_eq!(format_short_date(aug, false), "Mon, Aug 17, 2026");
    }
}

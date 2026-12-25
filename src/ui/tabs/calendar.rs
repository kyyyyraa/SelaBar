use crate::backend::{gcal, lrc::urlencode, store::StoreManager, system};
use crate::events::UiSender;
use crate::logic::ask::{format_tanggal_id, month_name_id};
use crate::logic::holidays::holiday_for;
use crate::state::{now_unix_ms, tr, CalendarEvent, ReminderItem};
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::widgets::{
    draw_icon_btn, CursorKind, HitRegistry, ScrollState, TextInputState, UiInput,
};
use chrono::{Datelike, Local, NaiveDate, TimeZone};

pub struct CalendarTabState {
    pub view_year: i32,
    pub view_month: u32,
    pub selected: NaiveDate,
    pub selected_event_id: Option<String>,
    pub sel_x_anim: f32,
    pub sel_y_anim: f32,
    pub detail_anim: f32,
    pub month_anim: f32,
    pub month_dir: f32,
    pub add_input: TextInputState,
    pub agenda_scroll: ScrollState,
    pub detail_scroll: ScrollState,
    pub syncing: bool,
    pub sync_ok: bool,
    pub sync_status: String,
    pub last_auto_sync_ms: u64,
}

impl Default for CalendarTabState {
    fn default() -> Self {
        let today = Local::now().date_naive();
        Self {
            view_year: today.year(),
            view_month: today.month(),
            selected: today,
            selected_event_id: None,
            sel_x_anim: -1.0,
            sel_y_anim: -1.0,
            detail_anim: 0.0,
            month_anim: 1.0,
            month_dir: 1.0,
            add_input: TextInputState::default(),
            agenda_scroll: ScrollState::default(),
            detail_scroll: ScrollState::default(),
            syncing: false,
            sync_ok: true,
            sync_status: String::new(),
            last_auto_sync_ms: 0,
        }
    }
}

pub fn calendar_rows_needed(offset: i64, dim: i64) -> i64 {
    ((offset + dim + 6) / 7).clamp(4, 6)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map(|d| d.day())
        .unwrap_or(30)
}

fn prev_year_month(y: i32, m: u32) -> (i32, u32) {
    if m <= 1 { (y - 1, 12) } else { (y, m - 1) }
}

fn next_year_month(y: i32, m: u32) -> (i32, u32) {
    if m >= 12 { (y + 1, 1) } else { (y, m + 1) }
}

fn parse_event_line(raw: &str, date: NaiveDate) -> Option<(String, String, String, i64, i64, String)> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }

    let meeting = system::detect_meeting_link(text);
    let cleaned_input = if let Some(ref ml) = meeting {
        text.replace(&ml.url, " ")
    } else {
        text.to_string()
    };

    let mut start_str = "09:00".to_string();
    let mut end_str = String::new();
    let mut title_parts: Vec<&str> = Vec::new();

    for tok in cleaned_input.split_whitespace() {
        if let Some((a, b)) = tok.split_once('-') {
            if let (Some(sa), Some(sb)) = (parse_hhmm(a), parse_hhmm(b)) {
                start_str = sa;
                end_str = sb;
                continue;
            }
        }
        if let Some(sa) = parse_hhmm(tok) {
            start_str = sa;
            continue;
        }
        title_parts.push(tok);
    }

    let title = if title_parts.is_empty() {
        meeting
            .as_ref()
            .map(|m| m.provider.label().to_string())
            .unwrap_or_else(|| text.to_string())
    } else {
        title_parts.join(" ")
    };

    let note = meeting.map(|m| m.url).unwrap_or_default();
    let at_ms = to_epoch_ms(date, &start_str);
    let end_at_ms = if !end_str.is_empty() {
        to_epoch_ms(date, &end_str)
    } else {
        0
    };

    Some((title, start_str, end_str, at_ms, end_at_ms, note))
}

fn parse_hhmm(tok: &str) -> Option<String> {
    let clean = tok.trim().replace('.', ":");
    let (h, m) = clean.split_once(':')?;
    let hh: u32 = h.parse().ok()?;
    let mm: u32 = m.parse().ok()?;
    if hh < 24 && mm < 60 {
        Some(format!("{:02}:{:02}", hh, mm))
    } else {
        None
    }
}

fn to_epoch_ms(d: NaiveDate, hhmm: &str) -> i64 {
    let (h, m) = hhmm.split_once(':').unwrap_or(("09", "00"));
    let hh = h.parse::<u32>().unwrap_or(9);
    let mm = m.parse::<u32>().unwrap_or(0);
    d.and_hms_opt(hh, mm, 0)
        .and_then(|ndt| Local.from_local_datetime(&ndt).single())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(now_unix_ms)
}

fn month_name_en(m: u32) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn short_dow(d: NaiveDate, is_id: bool) -> &'static str {
    match (d.weekday(), is_id) {
        (chrono::Weekday::Mon, true) => "Sen",
        (chrono::Weekday::Tue, true) => "Sel",
        (chrono::Weekday::Wed, true) => "Rab",
        (chrono::Weekday::Thu, true) => "Kam",
        (chrono::Weekday::Fri, true) => "Jum",
        (chrono::Weekday::Sat, true) => "Sab",
        (chrono::Weekday::Sun, true) => "Min",
        (chrono::Weekday::Mon, false) => "Mon",
        (chrono::Weekday::Tue, false) => "Tue",
        (chrono::Weekday::Wed, false) => "Wed",
        (chrono::Weekday::Thu, false) => "Thu",
        (chrono::Weekday::Fri, false) => "Fri",
        (chrono::Weekday::Sat, false) => "Sat",
        (chrono::Weekday::Sun, false) => "Sun",
    }
}

fn short_month(m: u32, is_id: bool) -> &'static str {
    match (m, is_id) {
        (1, _) => "Jan",
        (2, _) => "Feb",
        (3, _) => "Mar",
        (4, _) => "Apr",
        (5, true) => "Mei",
        (5, false) => "May",
        (6, _) => "Jun",
        (7, _) => "Jul",
        (8, true) => "Agu",
        (8, false) => "Aug",
        (9, _) => "Sep",
        (10, true) => "Okt",
        (10, false) => "Oct",
        (11, _) => "Nov",
        (12, true) => "Des",
        (12, false) => "Dec",
        _ => "",
    }
}

fn format_date_en_long(d: NaiveDate) -> String {
    let dow = match d.weekday() {
        chrono::Weekday::Mon => "Monday",
        chrono::Weekday::Tue => "Tuesday",
        chrono::Weekday::Wed => "Wednesday",
        chrono::Weekday::Thu => "Thursday",
        chrono::Weekday::Fri => "Friday",
        chrono::Weekday::Sat => "Saturday",
        chrono::Weekday::Sun => "Sunday",
    };
    format!("{}, {} {} {}", dow, d.day(), month_name_en(d.month()), d.year())
}

fn event_dot_color(ev: &CalendarEvent) -> Color {
    let hex = ev.calendar_color.trim();
    if hex.starts_with('#') && hex.len() >= 7 {
        Color::from_hex(hex)
    } else if !ev.gcal_id.is_empty() {
        Color::rgb(66, 133, 244) // Google Calendar Blue (#4285F4)
    } else {
        Color::rgb(3, 155, 229) // Google Calendar Peacock (#039BE5)
    }
}

fn grid_event_dot_color(ev: &CalendarEvent) -> Color {
    let hex = ev.calendar_color.trim();
    if hex.starts_with('#') && hex.len() >= 7 {
        Color::from_hex(hex)
    } else if !ev.gcal_id.is_empty() {
        Color::rgb(245, 158, 11)
    } else {
        Color::rgb(56, 189, 248)
    }
}

fn initials_from_name(raw: &str) -> String {
    let cleaned = raw.split('@').next().unwrap_or(raw).trim();
    let mut parts = cleaned
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty());
    let first = parts.next().and_then(|s| s.chars().next());
    let second = parts.next().and_then(|s| s.chars().next());
    match (first, second) {
        (Some(a), Some(b)) => format!("{}{}", a.to_ascii_uppercase(), b.to_ascii_uppercase()),
        (Some(a), None) => a.to_ascii_uppercase().to_string(),
        _ => "?".to_string(),
    }
}

fn avatar_palette(idx: usize) -> Color {
    match idx % 5 {
        0 => Color::rgb(131, 43, 86),
        1 => Color::rgb(37, 92, 86),
        2 => Color::rgb(63, 98, 43),
        3 => Color::rgb(59, 82, 132),
        _ => Color::rgb(112, 74, 46),
    }
}

fn event_status_badge(ev: &CalendarEvent, now_ms: i64, is_id: bool) -> (&'static str, Color, Color) {
    if ev.time.is_empty() {
        return (
            tr(is_id, "all day", "seharian"),
            Color::white(0.08),
            Color::white(0.66),
        );
    }
    let end_ms = if ev.end_at > ev.at {
        ev.end_at
    } else {
        ev.at + 3_600_000
    };
    if now_ms >= end_ms {
        (
            tr(is_id, "ended", "selesai"),
            Color::white(0.08),
            Color::white(0.55),
        )
    } else if now_ms >= ev.at {
        (
            tr(is_id, "live", "berlangsung"),
            Color::rgba(34, 197, 94, 0.20),
            Color::rgb(134, 239, 172),
        )
    } else {
        (
            tr(is_id, "upcoming", "akan datang"),
            Color::rgba(56, 189, 248, 0.16),
            Color::rgb(125, 211, 252),
        )
    }
}

fn delete_event_two_way(
    ev: &CalendarEvent,
    events: &[CalendarEvent],
    reminders: &[ReminderItem],
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
) {
    let next_cal: Vec<CalendarEvent> = events.iter().filter(|e| e.id != ev.id).cloned().collect();
    let next_rem: Vec<ReminderItem> = reminders.iter().filter(|r| r.id != ev.id).cloned().collect();
    if let Ok(v) = serde_json::to_value(next_cal) {
        store.set(Some(ui), "calendarEvents", v);
    }
    if let Ok(v) = serde_json::to_value(next_rem) {
        store.set(Some(ui), "reminders", v);
    }
    if !ev.gcal_id.trim().is_empty() {
        let st_c = store.clone();
        let ui_c = ui.clone();
        let cid = ev.gcal_calendar_id.clone();
        let gid = ev.gcal_id.clone();
        rt.spawn(async move {
            gcal::push_delete_event(st_c, ui_c, cid, gid).await;
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_calendar(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    is_24h: bool,
    is_id: bool,
    gcal_enabled: bool,
    events: &[CalendarEvent],
    reminders: &[ReminderItem],
    state: &mut CalendarTabState,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    let area = Rect::new(
        notch_rect.x + 14.0,
        notch_rect.y + 40.0,
        notch_rect.w - 28.0,
        notch_rect.h - 52.0,
    );
    let left_w = 228.0;
    let left = Rect::new(area.x, area.y, left_w, area.h);
    let right = Rect::new(left.right() + 14.0, area.y, (area.w - left_w - 14.0).max(200.0), area.h);

    // Clear stale event selection if the user deleted it elsewhere or synced it away.
    if let Some(ref sel_id) = state.selected_event_id {
        if !events.iter().any(|e| &e.id == sel_id) {
            state.selected_event_id = None;
        }
    }

    // Auto-refresh Google Calendar shortly after opening Calendar tab (debounced >= 15s)
    if gcal_enabled
        && !state.syncing
        && (state.last_auto_sync_ms == 0 || input.now_ms.saturating_sub(state.last_auto_sync_ms) >= 15_000)
    {
        state.last_auto_sync_ms = input.now_ms.max(1);
        state.syncing = true;
        let st_c = store.clone();
        let ui_c = ui.clone();
        rt.spawn(async move {
            let _ = gcal::sync_events(&st_c, &ui_c).await;
        });
    }

    // LEFT PANEL — FRAMELESS (no card box): Bold Month + muted Year on left, [< | Today | >] on right
    let month_lbl = if is_id {
        month_name_id(state.view_month)
    } else {
        month_name_en(state.view_month)
    };
    let m_style = TextStyle::default()
        .size(13.5)
        .bold()
        .color(Color::white(0.96))
        .vcenter()
        .nowrap();
    let (mw, _) = d2d.measure_text(month_lbl, 120.0, &m_style);
    d2d.draw_text(month_lbl, Rect::new(left.x + 2.0, left.y + 1.0, mw + 4.0, 22.0), &m_style);
    d2d.draw_text(
        &state.view_year.to_string(),
        Rect::new(left.x + 6.0 + mw, left.y + 1.0, 48.0, 22.0),
        &TextStyle::default()
            .size(13.5)
            .medium()
            .color(Color::white(0.40))
            .vcenter()
            .nowrap(),
    );

    // Compact [< | Today | >] segmented pill
    let today = Local::now().date_naive();
    let nav_pill = Rect::new(left.right() - 88.0, left.y + 1.0, 88.0, 22.0);
    d2d.fill_rounded_rect(nav_pill, 7.0, Color::white(0.055));
    d2d.stroke_rounded_rect(nav_pill, 7.0, 1.0, Color::white(0.09));

    let prev_r = Rect::new(nav_pill.x, nav_pill.y, 22.0, nav_pill.h);
    let today_r = Rect::new(nav_pill.x + 22.0, nav_pill.y, 44.0, nav_pill.h);
    let next_r = Rect::new(nav_pill.x + 66.0, nav_pill.y, 22.0, nav_pill.h);

    let ph = hits.register(
        "cal_prev",
        prev_r,
        CursorKind::Pointer,
        Some(tr(is_id, "Previous month", "Bulan sebelumnya").to_string()),
        input,
    );
    let th = hits.register(
        "cal_today",
        today_r,
        CursorKind::Pointer,
        Some(tr(is_id, "Jump to today", "Kembali ke hari ini").to_string()),
        input,
    );
    let nh = hits.register(
        "cal_next",
        next_r,
        CursorKind::Pointer,
        Some(tr(is_id, "Next month", "Bulan berikutnya").to_string()),
        input,
    );
    if ph.hovered {
        d2d.fill_rounded_rect(prev_r.inset(1.0, 1.0), 6.0, Color::white(0.08));
    }
    if th.hovered {
        d2d.fill_rect(today_r.inset(0.0, 1.0), Color::white(0.08));
    }
    if nh.hovered {
        d2d.fill_rounded_rect(next_r.inset(1.0, 1.0), 6.0, Color::white(0.08));
    }
    d2d.draw_line(
        today_r.x,
        nav_pill.y + 4.0,
        today_r.x,
        nav_pill.bottom() - 4.0,
        1.0,
        Color::white(0.08),
    );
    d2d.draw_line(
        next_r.x,
        nav_pill.y + 4.0,
        next_r.x,
        nav_pill.bottom() - 4.0,
        1.0,
        Color::white(0.08),
    );
    d2d.draw_icon(
        IconId::ChevronLeft,
        Rect::new(prev_r.center_x() - 5.5, prev_r.center_y() - 5.5, 11.0, 11.0),
        Color::white(if ph.hovered { 0.92 } else { 0.68 }),
        1.9,
        1.0,
    );
    d2d.draw_text(
        tr(is_id, "Today", "Today"),
        today_r,
        &TextStyle::default()
            .size(10.0)
            .medium()
            .color(Color::white(if th.hovered { 0.96 } else { 0.78 }))
            .center()
            .vcenter(),
    );
    d2d.draw_icon(
        IconId::ChevronRight,
        Rect::new(next_r.center_x() - 5.5, next_r.center_y() - 5.5, 11.0, 11.0),
        Color::white(if nh.hovered { 0.92 } else { 0.68 }),
        1.9,
        1.0,
    );

    if ph.clicked {
        let (py, pm) = prev_year_month(state.view_year, state.view_month);
        state.view_year = py;
        state.view_month = pm;
        state.month_dir = -1.0;
        state.month_anim = 0.0;
    }
    if th.clicked {
        state.view_year = today.year();
        state.view_month = today.month();
        state.selected = today;
        state.selected_event_id = None;
        state.month_dir = -1.0;
        state.month_anim = 0.0;
    }
    if nh.clicked {
        let (ny, nm) = next_year_month(state.view_year, state.view_month);
        state.view_year = ny;
        state.view_month = nm;
        state.month_dir = 1.0;
        state.month_anim = 0.0;
    }

    // Weekday row (Mon-Sun — muted gray matching screenshot)
    let gx = left.x;
    let cw = left.w / 7.0;
    let dows = if is_id {
        ["S", "S", "R", "K", "J", "S", "M"]
    } else {
        ["M", "T", "W", "T", "F", "S", "S"]
    };
    let dow_y = left.y + 25.0;
    for (i, d) in dows.iter().enumerate() {
        d2d.draw_text(
            d,
            Rect::new(gx + i as f32 * cw, dow_y, cw, 15.0),
            &TextStyle::default()
                .size(9.5)
                .semibold()
                .color(Color::white(0.42))
                .center()
                .vcenter(),
        );
    }

    // 6x7 full month cells (including dimmed prev/next month days + multi-color event dots)
    let first_of_month =
        NaiveDate::from_ymd_opt(state.view_year, state.view_month, 1).unwrap_or(today);
    let offset = first_of_month.weekday().num_days_from_monday() as i64;
    let dim = days_in_month(state.view_year, state.view_month) as i64;
    let (py, pm) = prev_year_month(state.view_year, state.view_month);
    let prev_dim = days_in_month(py, pm) as i64;
    let (ny, nm) = next_year_month(state.view_year, state.view_month);

    let dt = input.dt.max(0.001);
    state.month_anim = (state.month_anim + dt * 6.0).min(1.0);
    let m_ease = 1.0 - (1.0 - state.month_anim).powi(3);
    let m_dx = (1.0 - m_ease) * 8.0 * state.month_dir;

    let grid_top = dow_y + 16.0;
    let rows_needed = calendar_rows_needed(offset, dim);
    let ch = ((left.bottom() - grid_top) / rows_needed as f32).clamp(24.0, 31.0);

    // Pre-pass: smooth selected-date pill sliding in grid-relative (col, row) coordinates
    let mut sel_target: Option<(f32, f32)> = None;
    for row in 0..rows_needed {
        for col in 0..7 {
            let rel = (row * 7 + col) as i64 - offset + 1;
            let date = if rel < 1 {
                NaiveDate::from_ymd_opt(py, pm, (prev_dim + rel) as u32)
            } else if rel > dim {
                NaiveDate::from_ymd_opt(ny, nm, (rel - dim) as u32)
            } else {
                NaiveDate::from_ymd_opt(state.view_year, state.view_month, rel as u32)
            };
            if date == Some(state.selected) {
                sel_target = Some((col as f32, row as f32));
                break;
            }
        }
        if sel_target.is_some() {
            break;
        }
    }
    if let Some((tc, tr_f)) = sel_target {
        if state.sel_x_anim < 0.0 || (tc - state.sel_x_anim).hypot(tr_f - state.sel_y_anim) > 6.5 {
            state.sel_x_anim = tc;
            state.sel_y_anim = tr_f;
        } else {
            let sk = (1.0 - (-20.0 * dt).exp()).clamp(0.08, 1.0);
            state.sel_x_anim += (tc - state.sel_x_anim) * sk;
            state.sel_y_anim += (tr_f - state.sel_y_anim) * sk;
            if (tc - state.sel_x_anim).abs() < 0.01 {
                state.sel_x_anim = tc;
            }
            if (tr_f - state.sel_y_anim).abs() < 0.01 {
                state.sel_y_anim = tr_f;
            }
        }
        let px = gx + m_dx + state.sel_x_anim * cw + cw * 0.5 - 13.0;
        let py_sel = grid_top + state.sel_y_anim * ch + ch * 0.5 - 12.0;
        d2d.fill_rounded_rect(Rect::new(px, py_sel, 26.0, 24.0), 7.5, Color::rgb(239, 68, 68));
    }

    let grid_clip = Rect::new(gx - 4.0, grid_top - 2.0, left.w + 8.0, (left.bottom() - grid_top + 4.0).max(20.0));
    let pushed_m_fade = d2d.push_opacity_layer(grid_clip, m_ease.max(0.04));
    let mut gy = grid_top;

    for row in 0..rows_needed {
        for col in 0..7 {
            let rel = (row * 7 + col) as i64 - offset + 1;
            let (date, in_month) = if rel < 1 {
                let d = (prev_dim + rel) as u32;
                (NaiveDate::from_ymd_opt(py, pm, d), false)
            } else if rel > dim {
                let d = (rel - dim) as u32;
                (NaiveDate::from_ymd_opt(ny, nm, d), false)
            } else {
                (
                    NaiveDate::from_ymd_opt(state.view_year, state.view_month, rel as u32),
                    true,
                )
            };
            let Some(date) = date else {
                continue;
            };
            let day = date.day();
            let date_iso = date.format("%Y-%m-%d").to_string();
            let day_evts: Vec<&CalendarEvent> =
                events.iter().filter(|e| e.date == date_iso).collect();
            let is_today = date == today;
            let is_sel = date == state.selected;
            let is_sunday = col == 6;
            let holiday = holiday_for(date);

            let cr = Rect::new(gx + m_dx + col as f32 * cw, gy, cw, ch);
            let dh = hits.register(
                format!("cal_cell_{}_{}", row, col),
                cr,
                CursorKind::Pointer,
                holiday.map(|h| {
                    if h.is_cuti {
                        format!("{}: {}", tr(is_id, "Collective Leave", "Cuti Bersama"), h.name)
                    } else {
                        format!("{}: {}", tr(is_id, "National Holiday", "Libur Nasional"), h.name)
                    }
                }),
                input,
            );

            let badge = Rect::new(
                cr.center_x() - 13.0,
                cr.center_y() - 12.0,
                26.0,
                24.0,
            );

            if is_sel {
                // Smooth sliding red badge already drawn under text
            } else if is_today {
                d2d.fill_rounded_rect(badge, 7.5, Color::white(0.14));
                d2d.stroke_rounded_rect(badge, 7.5, 1.0, Color::white(0.32));
            } else if let Some(h) = holiday {
                if in_month {
                    let fill = if h.is_cuti {
                        Color::rgba(251, 191, 36, if dh.hovered { 0.22 } else { 0.12 })
                    } else {
                        Color::rgba(248, 113, 113, if dh.hovered { 0.24 } else { 0.14 })
                    };
                    d2d.fill_rounded_rect(badge, 7.5, fill);
                }
            } else if dh.hovered {
                d2d.fill_rounded_rect(badge, 7.5, Color::white(0.07));
            }

            let fg = if is_sel {
                Color::white(0.99)
            } else if !in_month {
                Color::white(0.24)
            } else if is_today {
                Color::white(0.98)
            } else if let Some(h) = holiday {
                if h.is_cuti {
                    Color::rgb(253, 224, 71)
                } else {
                    Color::rgb(252, 165, 165)
                }
            } else if is_sunday {
                Color::rgb(248, 113, 113)
            } else {
                Color::white(0.88)
            };

            let num_y_shift = if !day_evts.is_empty() || holiday.is_some() {
                -2.0
            } else {
                0.0
            };
            d2d.draw_text(
                &day.to_string(),
                Rect::new(cr.x, cr.y + num_y_shift, cr.w, cr.h),
                &TextStyle::default()
                    .size(10.5)
                    .semibold()
                    .color(fg)
                    .center()
                    .vcenter(),
            );

            // Multi-color event dots (up to 4) centered under date number
            let mut dot_colors: Vec<Color> = day_evts
                .iter()
                .take(4)
                .map(|ev| {
                    let c = grid_event_dot_color(ev);
                    if in_month || is_sel { c } else { c.with_alpha(0.35) }
                })
                .collect();
            if dot_colors.len() < 4 && holiday.is_some() {
                dot_colors.push(if in_month || is_sel {
                    Color::rgb(248, 113, 113)
                } else {
                    Color::rgba(248, 113, 113, 0.35)
                });
            }
            if !dot_colors.is_empty() {
                let n = dot_colors.len();
                let spacing = 4.4;
                let total_span = (n as f32 - 1.0) * spacing;
                let dot_y = badge.bottom() - 3.6;
                for (di, col_dot) in dot_colors.into_iter().enumerate() {
                    let dx = badge.center_x() - total_span * 0.5 + di as f32 * spacing;
                    d2d.fill_circle(dx, dot_y, 1.45, col_dot);
                }
            }

            if dh.clicked {
                state.selected = date;
                state.selected_event_id = None;
                if !in_month {
                    state.month_dir = if date.month() > state.view_month || date.year() > state.view_year { 1.0 } else { -1.0 };
                    state.month_anim = 0.0;
                    state.view_year = date.year();
                    state.view_month = date.month();
                }
            }
        }
        gy += ch;
    }
    if pushed_m_fade {
        d2d.pop_layer();
    }

    // RIGHT PANEL — sleek dark rounded card (List by default, Detail View on click)
    d2d.fill_rounded_rect(right, 14.0, Color::white(0.036));
    d2d.stroke_rounded_rect(right, 14.0, 1.0, Color::white(0.08));

    let detail_target = if state.selected_event_id.is_some() { 1.0 } else { 0.0 };
    let dk = (1.0 - (-16.0 * dt).exp()).clamp(0.06, 1.0);
    state.detail_anim += (detail_target - state.detail_anim) * dk;
    if (detail_target - state.detail_anim).abs() < 0.002 {
        state.detail_anim = detail_target;
    }

    if let Some(sel_id) = state.selected_event_id.clone() {
        if let Some(ev) = events.iter().find(|e| e.id == sel_id).cloned() {
            let d_ease = 1.0 - (1.0 - state.detail_anim).powi(3);
            let anim_right = Rect::new(right.x + (1.0 - d_ease) * 10.0, right.y, right.w, right.h);
            let pushed_df = d2d.push_opacity_layer(right, d_ease.max(0.04));
            draw_event_detail(
                d2d,
                hits,
                anim_right,
                &ev,
                events,
                reminders,
                is_24h,
                is_id,
                state,
                store,
                ui,
                rt,
                input,
            );
            if pushed_df {
                d2d.pop_layer();
            }
            return;
        }
    }

    let l_alpha = 1.0 - state.detail_anim;
    let pushed_lf = d2d.push_opacity_layer(right, l_alpha.max(0.04));
    draw_agenda_list(
        d2d,
        hits,
        right,
        is_24h,
        is_id,
        gcal_enabled,
        events,
        reminders,
        state,
        store,
        ui,
        rt,
        input,
    );
    if pushed_lf {
        d2d.pop_layer();
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_agenda_list(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    right: Rect,
    is_24h: bool,
    is_id: bool,
    gcal_enabled: bool,
    events: &[CalendarEvent],
    reminders: &[ReminderItem],
    state: &mut CalendarTabState,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    let sel_iso = state.selected.format("%Y-%m-%d").to_string();
    let heading = if is_id {
        format_tanggal_id(state.selected)
    } else {
        format_date_en_long(state.selected)
    };
    let _sel_is_sun = state.selected.weekday().num_days_from_monday() == 6;
    let sel_holiday = holiday_for(state.selected);
    let sync_pad = if gcal_enabled { 28.0 } else { 0.0 };
    d2d.draw_text(
        &heading,
        Rect::new(right.x + 14.0, right.y + 10.0, right.w - 28.0 - sync_pad, 20.0),
        &TextStyle::default()
            .size(12.2)
            .semibold()
            .color(Color::rgb(232, 234, 237)) // Crisp Google Dark mode heading (#E8EAED), never neon pink
            .vcenter()
            .ellipsis(),
    );

    if gcal_enabled {
        let sync_r = Rect::new(right.right() - 32.0, right.y + 10.0, 20.0, 20.0);
        if draw_icon_btn(
            d2d,
            hits,
            "cal_gcal_sync",
            sync_r,
            IconId::Refresh,
            11.5,
            if state.syncing {
                Color::rgb(138, 180, 248)
            } else {
                Color::white(0.68)
            },
            Color::white(0.08),
            Some(tr(is_id, "Sync Google Calendar", "Sinkronkan Google Calendar")),
            input,
        ) && !state.syncing
        {
            state.syncing = true;
            let st_c = store.clone();
            let ui_c = ui.clone();
            rt.spawn(async move {
                let _ = gcal::sync_events(&st_c, &ui_c).await;
            });
        }
    }

    let mut panel_y = right.y + 34.0;
    if gcal_enabled && !state.sync_ok && !state.sync_status.is_empty() {
        let err_r = Rect::new(right.x + 12.0, panel_y, right.w - 24.0, 22.0);
        // Calm Material dark warning chip (replaces harsh neon yellow)
        d2d.fill_rounded_rect(err_r, 6.0, Color::rgba(255, 255, 255, 0.055));
        d2d.stroke_rounded_rect(err_r, 6.0, 1.0, Color::rgba(253, 214, 99, 0.24));
        d2d.fill_rounded_rect(
            Rect::new(err_r.x + 1.5, err_r.y + 4.0, 3.0, err_r.h - 8.0),
            1.5,
            Color::rgb(253, 214, 99),
        );
        d2d.draw_text(
            &state.sync_status,
            Rect::new(err_r.x + 10.0, err_r.y, err_r.w - 16.0, err_r.h),
            &TextStyle::default()
                .size(9.6)
                .medium()
                .color(Color::rgb(246, 210, 139))
                .vcenter()
                .ellipsis(),
        );
        panel_y += 26.0;
    }
    if let Some(h) = sel_holiday {
        let banner_r = Rect::new(right.x + 12.0, panel_y, right.w - 24.0, 22.0);
        // Official Google Calendar Holidays color: Basil Green (#0B8043 / #33B679)
        let (bar_col, bg, border, fg, prefix) = if h.is_cuti {
            (
                Color::rgb(3, 155, 229),
                Color::rgba(3, 155, 229, 0.14),
                Color::rgba(138, 180, 248, 0.22),
                Color::rgb(210, 227, 252),
                tr(is_id, "Collective Leave", "Cuti Bersama"),
            )
        } else {
            (
                Color::rgb(51, 182, 121),
                Color::rgba(11, 128, 67, 0.22),
                Color::rgba(51, 182, 121, 0.28),
                Color::rgb(206, 234, 214),
                tr(is_id, "National Holiday", "Libur Nasional"),
            )
        };
        d2d.fill_rounded_rect(banner_r, 6.0, bg);
        d2d.stroke_rounded_rect(banner_r, 6.0, 1.0, border);
        d2d.fill_rounded_rect(
            Rect::new(banner_r.x + 1.5, banner_r.y + 4.0, 3.0, banner_r.h - 8.0),
            1.5,
            bar_col,
        );
        d2d.draw_text(
            &format!("{} • {}", prefix, h.name),
            Rect::new(banner_r.x + 10.0, banner_r.y, banner_r.w - 16.0, banner_r.h),
            &TextStyle::default()
                .size(10.0)
                .medium()
                .color(fg)
                .vcenter()
                .ellipsis(),
        );
        panel_y += 26.0;
    }

    let add_r = Rect::new(right.x + 12.0, panel_y, right.w - 24.0, 26.0);
    let add_act = state.add_input.draw(
        d2d,
        hits,
        "cal_add_inp",
        add_r,
        tr(is_id, "Add event - e.g. Dinner 20:00", "Tambah event - mis. Makan 20:00"),
        false,
        None,
        input,
    );
    if add_act.submitted {
        if let Some((title, start, end, at_ms, end_at, note)) =
            parse_event_line(&state.add_input.text, state.selected)
        {
            let id = format!("cal{}", now_unix_ms());
            let new_ev = CalendarEvent {
                id: id.clone(),
                title: title.clone(),
                at: at_ms,
                date: sel_iso.clone(),
                time: start,
                end_time: end,
                end_at,
                note,
                ..Default::default()
            };
            let mut next_cal = events.to_vec();
            next_cal.push(new_ev.clone());
            if let Ok(v) = serde_json::to_value(next_cal) {
                store.set(Some(ui), "calendarEvents", v);
            }

            let mut next_rem = reminders.to_vec();
            next_rem.push(ReminderItem {
                id,
                at: at_ms,
                message: title,
            });
            if let Ok(v) = serde_json::to_value(next_rem) {
                store.set(Some(ui), "reminders", v);
            }
            if gcal_enabled {
                let st_c = store.clone();
                let ui_c = ui.clone();
                rt.spawn(async move {
                    gcal::push_create_event(st_c, ui_c, new_ev).await;
                });
            }
            state.add_input.clear();
        }
    }

    let day_events: Vec<&CalendarEvent> = {
        let mut v: Vec<&CalendarEvent> = events.iter().filter(|e| e.date == sel_iso).collect();
        v.sort_by_key(|e| e.at);
        v
    };

    let list_top = add_r.bottom() + 6.0;
    let list_r = Rect::new(
        right.x + 10.0,
        list_top,
        right.w - 20.0,
        (right.bottom() - 8.0 - list_top).max(40.0),
    );
    if day_events.is_empty() {
        d2d.draw_text(
            tr(is_id, "No events on this date", "Tidak ada event pada tanggal ini"),
            list_r,
            &TextStyle::default()
                .size(11.0)
                .color(Color::white(0.35))
                .center()
                .vcenter(),
        );
        return;
    }

    let content_h = day_events.len() as f32 * 30.0;
    state.agenda_scroll.update_bounds(list_r.h, content_h, input);
    state.agenda_scroll.handle_wheel(list_r, false, input);

    d2d.push_clip_rect(list_r);
    let mut ey = list_r.y - state.agenda_scroll.offset;
    for (idx, ev) in day_events.iter().enumerate() {
        let row = Rect::new(list_r.x, ey, list_r.w - 6.0, 26.0);
        if row.bottom() >= list_r.y && row.y <= list_r.bottom() {
            let rh = hits.register(
                format!("cal_evt_{}", idx),
                row,
                CursorKind::Pointer,
                Some(tr(is_id, "Click to view details", "Klik untuk lihat detail").to_string()),
                input,
            );
            if rh.hovered {
                d2d.fill_rounded_rect(row, 8.0, Color::white(0.065));
            }
            let dot_col = event_dot_color(ev);
            d2d.fill_circle(row.x + 8.0, row.center_y(), 3.0, dot_col);

            let time_label = if ev.time.is_empty() {
                tr(is_id, "All day", "Seharian").to_string()
            } else {
                let start_lbl = crate::state::format_hhmm_str(&ev.time, is_24h);
                if !ev.end_time.is_empty() {
                    let end_lbl = crate::state::format_hhmm_str(&ev.end_time, is_24h);
                    format!("{}-{}", start_lbl, end_lbl)
                } else {
                    start_lbl
                }
            };
            let pill_st = TextStyle::default()
                .size(9.5)
                .medium()
                .color(Color::rgb(174, 203, 250)) // Calm Google Calendar light blue (#AECBFA)
                .center()
                .vcenter()
                .nowrap();
            let (tw, _) = d2d.measure_text(&time_label, 140.0, &pill_st);
            let pill_w = (tw + 12.0).clamp(42.0, 120.0);
            let pill = Rect::new(row.x + 15.0, row.center_y() - 9.0, pill_w, 18.0);
            d2d.fill_rounded_rect(pill, 6.0, Color::rgba(138, 180, 248, 0.12));
            d2d.draw_text(&time_label, pill, &pill_st);

            let meeting = system::detect_meeting_link(&ev.note)
                .or_else(|| system::detect_meeting_link(&ev.title));
            let display_title = if let Some(ref lk) = meeting {
                let stripped = ev.title.replace(&lk.url, "").trim().to_string();
                if stripped.is_empty() {
                    lk.provider.label().to_string()
                } else {
                    stripped
                }
            } else {
                ev.title.clone()
            };
            let join_w = if meeting.is_some() { 48.0 } else { 0.0 };
            d2d.draw_text(
                &display_title,
                Rect::new(
                    pill.right() + 7.0,
                    row.y,
                    (row.right() - pill.right() - 32.0 - join_w).max(40.0),
                    row.h,
                ),
                &TextStyle::default()
                    .size(11.5)
                    .color(Color::white(0.92))
                    .vcenter()
                    .ellipsis(),
            );

            let mut handled_sub_btn = false;
            if let Some(lk) = meeting {
                let jr = Rect::new(row.right() - 68.0, row.center_y() - 9.0, 42.0, 18.0);
                let jh = hits.register(
                    format!("cal_join_{}", idx),
                    jr,
                    CursorKind::Pointer,
                    Some(format!("{} {}", tr(is_id, "Join via", "Gabung via"), lk.provider.label())),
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
                    handled_sub_btn = true;
                    let lc = lk.clone();
                    rt.spawn(async move {
                        let _ = system::join_meeting_smart(lc).await;
                    });
                }
            }

            let del_r = Rect::new(row.right() - 22.0, row.center_y() - 9.0, 18.0, 18.0);
            let row_hovered = input.mouse_inside
                && list_r.contains(input.mouse_x, input.mouse_y)
                && row.contains(input.mouse_x, input.mouse_y);
            if row_hovered
                && draw_icon_btn(
                    d2d,
                    hits,
                    &format!("cal_del_{}", idx),
                    del_r,
                    IconId::Close,
                    10.5,
                    Color::white(0.55),
                    Color::rgba(239, 68, 68, 0.25),
                    Some(tr(is_id, "Delete event", "Hapus event")),
                    input,
                )
            {
                handled_sub_btn = true;
                delete_event_two_way(ev, events, reminders, store, ui, rt);
            }

            if rh.clicked && !handled_sub_btn {
                state.selected_event_id = Some(ev.id.clone());
                state.detail_scroll.offset = 0.0;
                state.detail_scroll.target = 0.0;
            }
        }
        ey += 30.0;
    }
    d2d.pop_clip_rect();
    state.agenda_scroll.draw_v_bar(d2d, list_r, input);
}

#[allow(clippy::too_many_arguments)]
fn draw_event_detail(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    right: Rect,
    ev: &CalendarEvent,
    events: &[CalendarEvent],
    reminders: &[ReminderItem],
    is_24h: bool,
    is_id: bool,
    state: &mut CalendarTabState,
    store: &StoreManager,
    ui: &UiSender,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    let pad_x = right.x + 14.0;
    let inner_w = (right.w - 28.0).max(160.0);

    // Top row: "< Wed 21" back button on left, colored dot + "CalendarName · Google" on right
    let ev_date = NaiveDate::parse_from_str(&ev.date, "%Y-%m-%d").unwrap_or(state.selected);
    let back_lbl = format!("{} {}", short_dow(ev_date, is_id), ev_date.day());
    let back_r = Rect::new(pad_x - 2.0, right.y + 8.0, 82.0, 20.0);
    let bh = hits.register(
        "cal_detail_back",
        back_r,
        CursorKind::Pointer,
        Some(tr(is_id, "Back to schedule list", "Kembali ke daftar jadwal").to_string()),
        input,
    );
    if bh.hovered {
        d2d.fill_rounded_rect(back_r, 6.0, Color::white(0.06));
    }
    d2d.draw_icon(
        IconId::ChevronLeft,
        Rect::new(back_r.x + 3.0, back_r.center_y() - 5.5, 11.0, 11.0),
        Color::white(if bh.hovered { 0.90 } else { 0.56 }),
        1.8,
        1.0,
    );
    d2d.draw_text(
        &back_lbl,
        Rect::new(back_r.x + 16.0, back_r.y, back_r.w - 18.0, back_r.h),
        &TextStyle::default()
            .size(11.0)
            .medium()
            .color(Color::white(if bh.hovered { 0.92 } else { 0.56 }))
            .vcenter(),
    );
    if bh.clicked {
        state.selected_event_id = None;
        return;
    }

    // Calendar source tag on top right
    let cal_tag = if !ev.gcal_id.is_empty() {
        let name = if ev.calendar_name.trim().is_empty() {
            "Primary"
        } else {
            ev.calendar_name.trim()
        };
        format!("{} · Google", name)
    } else {
        "SelaBar".to_string()
    };
    let tag_st = TextStyle::default()
        .size(10.5)
        .medium()
        .color(Color::white(0.54))
        .right()
        .vcenter()
        .ellipsis();
    let (tag_w, _) = d2d.measure_text(&cal_tag, inner_w * 0.58, &tag_st);
    let tag_draw_w = tag_w.min(inner_w * 0.58);
    let tag_x = right.right() - 14.0 - tag_draw_w;
    d2d.fill_circle(tag_x - 8.0, right.y + 18.0, 3.3, event_dot_color(ev));
    d2d.draw_text(
        &cal_tag,
        Rect::new(tag_x, right.y + 8.0, tag_draw_w, 20.0),
        &tag_st,
    );

    let mut cy = right.y + 32.0;

    // Bold title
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
        Rect::new(pad_x, cy, inner_w, 22.0),
        &TextStyle::default()
            .size(14.5)
            .bold()
            .color(Color::white(0.96))
            .vcenter()
            .ellipsis(),
    );
    cy += 23.0;

    // Date/Time line + status pill (ended / live / upcoming)
    let date_head = format!(
        "{} {} {}",
        short_dow(ev_date, is_id),
        ev_date.day(),
        short_month(ev_date.month(), is_id)
    );
    let time_part = if ev.time.is_empty() {
        tr(is_id, "All day", "Seharian").to_string()
    } else {
        let s = crate::state::format_hhmm_str(&ev.time, is_24h).replace(':', ".");
        if !ev.end_time.is_empty() {
            let e = crate::state::format_hhmm_str(&ev.end_time, is_24h).replace(':', ".");
            format!("{} – {}", s, e)
        } else {
            s
        }
    };
    let time_line = format!("{} · {}", date_head, time_part);
    let time_st = TextStyle::default()
        .size(11.0)
        .color(Color::white(0.56))
        .vcenter()
        .nowrap();
    let (tw, _) = d2d.measure_text(&time_line, inner_w - 64.0, &time_st);
    d2d.draw_text(
        &time_line,
        Rect::new(pad_x, cy, tw.min(inner_w - 64.0), 18.0),
        &time_st,
    );

    let (badge_txt, badge_bg, badge_fg) = event_status_badge(ev, now_unix_ms(), is_id);
    let bst = TextStyle::default()
        .size(9.5)
        .semibold()
        .color(badge_fg)
        .center()
        .vcenter()
        .nowrap();
    let (bw, _) = d2d.measure_text(badge_txt, 80.0, &bst);
    let pill_r = Rect::new(
        (pad_x + tw + 8.0).min(right.right() - 14.0 - (bw + 12.0)),
        cy + 1.5,
        bw + 12.0,
        15.0,
    );
    d2d.fill_rounded_rect(pill_r, 7.5, badge_bg);
    d2d.draw_text(badge_txt, pill_r, &bst);
    cy += 22.0;

    // Optional Location row
    if !ev.location.trim().is_empty() {
        d2d.draw_icon(
            IconId::MapPin,
            Rect::new(pad_x, cy + 2.5, 12.5, 12.5),
            Color::white(0.50),
            1.8,
            1.0,
        );
        d2d.draw_text(
            ev.location.trim(),
            Rect::new(pad_x + 19.0, cy, inner_w - 19.0, 17.0),
            &TextStyle::default()
                .size(11.0)
                .color(Color::white(0.76))
                .vcenter()
                .ellipsis(),
        );
        cy += 20.0;
    }

    // Optional Attendees / Organizer row with overlapping circular avatars
    if !ev.organizer.trim().is_empty() || !ev.attendees.is_empty() {
        d2d.draw_icon(
            IconId::Users,
            Rect::new(pad_x, cy + 3.0, 12.5, 12.5),
            Color::white(0.50),
            1.8,
            1.0,
        );
        let mut people: Vec<String> = Vec::new();
        if !ev.organizer.trim().is_empty() {
            people.push(ev.organizer.trim().to_string());
        }
        for a in &ev.attendees {
            let t = a.trim();
            if !t.is_empty() && !people.iter().any(|p| p.eq_ignore_ascii_case(t)) {
                people.push(t.to_string());
            }
        }
        let shown_avatars = people.len().min(3);
        let mut av_x = pad_x + 26.0;
        for i in 0..shown_avatars {
            let cx = av_x + i as f32 * 11.5;
            let acy = cy + 9.0;
            d2d.fill_circle(cx, acy, 8.2, Color::rgb(20, 22, 28));
            d2d.fill_circle(cx, acy, 7.2, avatar_palette(i));
            let ini = initials_from_name(&people[i]);
            d2d.draw_text(
                &ini,
                Rect::new(cx - 7.0, acy - 7.0, 14.0, 14.0),
                &TextStyle::default()
                    .size(7.2)
                    .bold()
                    .color(Color::white(0.95))
                    .center()
                    .vcenter(),
            );
        }
        av_x += (shown_avatars.saturating_sub(1) as f32) * 11.5 + 14.0;

        let summary_txt = if !ev.organizer.trim().is_empty() {
            let guest_cnt = ev
                .attendees
                .iter()
                .filter(|a| !a.trim().eq_ignore_ascii_case(ev.organizer.trim()))
                .count();
            if guest_cnt > 0 {
                format!(
                    "{} ({}) · {} {}",
                    ev.organizer.trim(),
                    tr(is_id, "organizer", "organizer"),
                    guest_cnt,
                    tr(is_id, "guests", "tamu")
                )
            } else {
                format!("{} (organizer)", ev.organizer.trim())
            }
        } else {
            format!("{} {}", people.len(), tr(is_id, "participants", "peserta"))
        };
        d2d.draw_text(
            &summary_txt,
            Rect::new(av_x, cy, (right.right() - 14.0 - av_x).max(40.0), 18.0),
            &TextStyle::default()
                .size(10.8)
                .color(Color::white(0.76))
                .vcenter()
                .ellipsis(),
        );
        cy += 22.0;
    }

    // Reserve bottom row (32px) for action buttons
    let actions_y = right.bottom() - 34.0;
    let desc_area_top = cy + 4.0;
    let desc_h = (actions_y - 6.0 - desc_area_top).max(16.0);

    // Subtle divider + scrollable wrapped description
    d2d.draw_line(
        pad_x,
        cy + 1.0,
        right.right() - 14.0,
        cy + 1.0,
        1.0,
        Color::white(0.07),
    );

    let note_txt = if ev.note.trim().is_empty() {
        tr(is_id, "No description.", "Tidak ada catatan.").to_string()
    } else {
        ev.note.trim().to_string()
    };
    let note_st = TextStyle::default()
        .size(11.0)
        .color(if ev.note.trim().is_empty() {
            Color::white(0.35)
        } else {
            Color::white(0.84)
        })
        .line_height(15.0);
    let note_r = Rect::new(pad_x, desc_area_top, inner_w, desc_h);
    let (_, measured_note_h) = d2d.measure_text(&note_txt, inner_w - 6.0, &note_st);
    state.detail_scroll.update_bounds(note_r.h, measured_note_h, input);
    state.detail_scroll.handle_wheel(note_r, false, input);

    d2d.push_clip_rect(note_r);
    d2d.draw_text(
        &note_txt,
        Rect::new(
            note_r.x,
            note_r.y - state.detail_scroll.offset,
            inner_w - 6.0,
            measured_note_h.max(note_r.h),
        ),
        &note_st,
    );
    d2d.pop_clip_rect();
    state.detail_scroll.draw_v_bar(d2d, note_r, input);

    // Bottom action buttons: Join Meeting (if link) | Open in Google Calendar (if html_link) | Map (if location) | Delete
    let mut bx = pad_x;
    let btn_h = 24.0;

    if let Some(lk) = meeting {
        let lbl = tr(is_id, "Join Meeting", "Join");
        let bw = 72.0;
        let jr = Rect::new(bx, actions_y, bw, btn_h);
        let jh = hits.register(
            "cal_detail_join",
            jr,
            CursorKind::Pointer,
            Some(format!("{} {}", tr(is_id, "Join via", "Gabung via"), lk.provider.label())),
            input,
        );
        d2d.fill_rounded_rect(
            jr,
            8.0,
            if jh.hovered {
                Color::rgb(59, 130, 246)
            } else {
                Color::rgb(37, 99, 235)
            },
        );
        d2d.draw_text(
            lbl,
            jr,
            &TextStyle::default()
                .size(10.5)
                .semibold()
                .color(Color::white(0.98))
                .center()
                .vcenter(),
        );
        if jh.clicked {
            let lc = lk.clone();
            rt.spawn(async move {
                let _ = system::join_meeting_smart(lc).await;
            });
        }
        bx += bw + 7.0;
    }

    if !ev.html_link.trim().is_empty() {
        let lbl = "Open in Google Calendar";
        let lst = TextStyle::default()
            .size(10.5)
            .medium()
            .color(Color::white(0.88))
            .vcenter()
            .nowrap();
        let (lw, _) = d2d.measure_text(lbl, 170.0, &lst);
        let bw = (lw + 28.0).min(right.right() - 44.0 - bx);
        if bw > 64.0 {
            let or_r = Rect::new(bx, actions_y, bw, btn_h);
            let oh = hits.register(
                "cal_detail_open_gcal",
                or_r,
                CursorKind::Pointer,
                Some("Open in Google Calendar".to_string()),
                input,
            );
            d2d.fill_rounded_rect(
                or_r,
                8.0,
                Color::white(if oh.hovered { 0.13 } else { 0.08 }),
            );
            d2d.stroke_rounded_rect(or_r, 8.0, 1.0, Color::white(0.11));
            d2d.draw_icon(
                IconId::ExternalLink,
                Rect::new(or_r.x + 8.0, or_r.center_y() - 5.5, 11.0, 11.0),
                Color::white(0.86),
                1.8,
                1.0,
            );
            d2d.draw_text(
                lbl,
                Rect::new(or_r.x + 22.0, or_r.y, or_r.w - 28.0, or_r.h),
                &lst,
            );
            if oh.clicked {
                system::open_url_async(&ev.html_link);
            }
            bx += bw + 7.0;
        }
    }

    if !ev.location.trim().is_empty() && bx + 60.0 <= right.right() - 38.0 {
        let bw = 58.0;
        let mr = Rect::new(bx, actions_y, bw, btn_h);
        let mh = hits.register(
            "cal_detail_map",
            mr,
            CursorKind::Pointer,
            Some(tr(is_id, "Open location in Google Maps", "Buka lokasi di Google Maps").to_string()),
            input,
        );
        d2d.fill_rounded_rect(
            mr,
            8.0,
            Color::white(if mh.hovered { 0.13 } else { 0.08 }),
        );
        d2d.stroke_rounded_rect(mr, 8.0, 1.0, Color::white(0.11));
        d2d.draw_icon(
            IconId::Map,
            Rect::new(mr.x + 8.0, mr.center_y() - 5.5, 11.0, 11.0),
            Color::white(0.86),
            1.8,
            1.0,
        );
        d2d.draw_text(
            "Map",
            Rect::new(mr.x + 22.0, mr.y, mr.w - 26.0, mr.h),
            &TextStyle::default()
                .size(10.5)
                .medium()
                .color(Color::white(0.88))
                .vcenter(),
        );
        if mh.clicked {
            let map_url = format!(
                "https://www.google.com/maps/search/?api=1&query={}",
                urlencode(ev.location.trim())
            );
            system::open_url_async(&map_url);
        }
    }

    let del_r = Rect::new(right.right() - 36.0, actions_y, 24.0, btn_h);
    if draw_icon_btn(
        d2d,
        hits,
        "cal_detail_del",
        del_r,
        IconId::Trash,
        12.0,
        Color::white(0.60),
        Color::rgba(239, 68, 68, 0.24),
        Some(tr(is_id, "Delete event", "Hapus event")),
        input,
    ) {
        delete_event_two_way(ev, events, reminders, store, ui, rt);
        state.selected_event_id = None;
    }
}

#[cfg(test)]
mod tests {
    use super::calendar_rows_needed;

    #[test]
    fn calendar_stops_at_last_row_containing_end_of_month() {
        // Dec 2026: Tue Dec 1 (offset=1), 31 days -> 32 cells -> 5 rows (ends Sun Jan 3)
        assert_eq!(calendar_rows_needed(1, 31), 5);
        // Oct 2026: Thu Oct 1 (offset=3), 31 days -> 34 cells -> 5 rows
        assert_eq!(calendar_rows_needed(3, 31), 5);
        // Feb 2027: Mon Feb 1 (offset=0), 28 days -> 28 cells -> 4 rows
        assert_eq!(calendar_rows_needed(0, 28), 4);
        // Aug 2026: Sat Aug 1 (offset=5), 31 days -> 36 cells -> 6 rows
        assert_eq!(calendar_rows_needed(5, 31), 6);
    }
}

//! Runs one desktop action for the agent: find the target, act with real input, and report what
//! happened.
//!
//! The report decides whether the model clicks again, so it only says what was observed. "No visible
//! change" is never worded as a failed click.

use super::executor::{
    execute_instant_desktop_action_inner, map_norm1000_to_screen_px, parse_hash_elem_id,
    request_user_approval, resolve_target_with_svc,
};
use crate::backend::input::{self, Button};
use crate::backend::open_windows::{self, Desktop};
use crate::backend::screen_probe::{window_area, Area, Change, Probe};
use crate::backend::ui_auto::{self, ElementEntry, ElementTable};
use crate::backend::ui_point::{self, Located, PointInfo};
use crate::backend::{approval_gate, system, win, BackendServices};
use crate::logic::intent::InstantDesktopAction;
use crate::logic::line_dsl::{self, SafetyVerdict};
use crate::logic::{screen_reader, takeover};
use serde_json::{Map, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const CHANGED: &str = "[layar berubah";
pub(crate) const NO_CHANGE: &str = "[belum terlihat perubahan";

const MAX_BATCH_STEPS: usize = 15;
const MAX_WAIT_MS: u64 = 30_000;
/// A second click on the same spot within this time is taken as "checking", not as a new request.
const REPEAT_WINDOW: Duration = Duration::from_secs(12);
const REPEAT_RADIUS: i32 = 14;
/// Above this share of changed screen the click opened a new view, so the same spot is a new button.
const NEW_VIEW_SHARE: f32 = 0.22;

/// One agent at a time holds the mouse. Two live tasks used to interleave their clicks.
static MOUSE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct LastClick {
    kind: &'static str,
    target: String,
    at: (i32, i32),
    when: Instant,
    seen: bool,
    share: f32,
    after: Option<Probe>,
    control: Option<PointInfo>,
}

static LAST_CLICK: Mutex<Option<LastClick>> = Mutex::new(None);

struct LastDrag {
    from: (i32, i32),
    when: Instant,
}

/// Dragging the same thing again within this time is mostly a search for a clip that did land.
const DRAG_REPEAT_WINDOW: Duration = Duration::from_secs(90);
static LAST_DRAG: Mutex<Option<LastDrag>> = Mutex::new(None);

/// Windows that opened because of an action, with the window that was in front before.
static OPENED: Mutex<Vec<(isize, isize)>> = Mutex::new(Vec::new());

/// What was read while scrolling, so the model does not have to scroll back for it.
#[derive(Default)]
struct ScrollLog {
    dir: String,
    turns: u32,
    known: std::collections::HashSet<String>,
    /// Read since the last report.
    fresh: Vec<String>,
}

impl ScrollLog {
    fn note(&mut self, screen: &screen_reader::Screen) {
        self.fresh.extend(screen.new_since(&self.known).into_iter().map(str::to_string));
        screen.remember_in(&mut self.known);
    }
}

/// Wheel notches that move a page by at most most of a screen, so nothing passes by unread.
fn notches_per_screen(window_height: i32, dpi: u32) -> u32 {
    let notch = 120.0 * dpi.max(96) as f32 / 96.0;
    ((window_height as f32 * 0.75 / notch) as u32).clamp(2, 12)
}
/// Screens read on the way of one long scroll.
const MAX_SCREENS_PER_SCROLL: u32 = 8;

/// Up, down, up: by then every part has been on screen.
const MAX_SCROLL_TURNS: u32 = 2;
static SCROLLED: Mutex<Option<ScrollLog>> = Mutex::new(None);

fn locked<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Call when a task starts.
pub(crate) fn forget_task() {
    forget_last_click();
    *locked(&LAST_DRAG) = None;
    locked(&OPENED).clear();
    *locked(&SCROLLED) = None;
    screen_reader::reset();
}

pub(crate) fn forget_last_click() {
    *LAST_CLICK.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// State shared by the steps of one tool call.
struct Ctx {
    in_batch: bool,
    /// The user already approved typing into the terminal that was in front.
    terminal_ok: bool,
    cancel: Option<Arc<AtomicBool>>,
    access_mode: String,
}

impl Ctx {
    fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

async fn probe() -> Option<Probe> {
    tokio::task::spawn_blocking(Probe::capture).await.ok().flatten()
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// Compares the screen before and after an action.
struct Watch {
    before: Option<Probe>,
    moving: Vec<bool>,
    at: Option<(i32, i32)>,
    area: Option<Area>,
}

struct Seen {
    change: Option<Change>,
    after: Option<Probe>,
}

impl Seen {
    fn changed(&self) -> bool {
        self.change.is_some_and(|c| c.seen())
    }
}

impl Watch {
    /// Call with the cursor already on the target, so its hover highlight is part of "before".
    async fn start(at: Option<(i32, i32)>, in_batch: bool) -> Self {
        tokio::time::sleep(Duration::from_millis(if in_batch { 20 } else { 40 })).await;
        let area = window_area(at);
        let first = probe().await;
        if in_batch {
            return Self { before: first, moving: Vec::new(), at, area };
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
        let before = probe().await;
        let moving = match (&first, &before) {
            (Some(a), Some(b)) => a.moving_cells(b),
            _ => Vec::new(),
        };
        Self { before, moving, at, area }
    }

    /// Waits for a first change, then for the screen to settle, so the next screenshot shows the
    /// result and not a half-open menu.
    async fn finish(self, in_batch: bool, stop: impl Fn(&Change) -> bool) -> Seen {
        let Some(before) = self.before else {
            return Seen { change: None, after: None };
        };
        let first_waits: &[u64] = if in_batch {
            &[45, 60, 90, 140, 180]
        } else {
            &[45, 60, 90, 130, 170, 220, 260]
        };
        let mut latest: Option<(Change, Probe)> = None;
        for ms in first_waits {
            tokio::time::sleep(Duration::from_millis(*ms)).await;
            let Some(now) = probe().await else { continue };
            let change = before.change_to(&now, self.at, &self.moving, self.area);
            let done = stop(&change);
            latest = Some((change, now));
            if done {
                break;
            }
        }
        let Some((mut change, mut now)) = latest else {
            return Seen { change: None, after: None };
        };
        if stop(&change) {
            for _ in 0..if in_batch { 5 } else { 9 } {
                tokio::time::sleep(Duration::from_millis(75)).await;
                let Some(next) = probe().await else { break };
                let still_moving = now.change_to(&next, self.at, &self.moving, self.area).seen();
                let total = before.change_to(&next, self.at, &self.moving, self.area);
                // Keep the largest change: a flash that is gone again still happened.
                if total.near + total.far >= change.near + change.far || total.window_changed {
                    change = total;
                }
                now = next;
                if !still_moving {
                    break;
                }
            }
        }
        Seen { change: Some(change), after: Some(now) }
    }
}

fn change_text(c: &Change) -> String {
    let what = if c.window_changed {
        ": jendela lain sekarang di depan"
    } else if c.share >= NEW_VIEW_SHARE {
        ": tampilan berganti"
    } else if c.near >= c.far {
        ": di sekitar target"
    } else {
        ": di bagian lain jendela"
    };
    format!("{CHANGED}{what}]")
}

/// Same control at another point, e.g. first the box and then the text of one checkbox. Where you
/// click inside a slider or text field matters, so those never count.
fn same_button(last: &LastClick, now: Option<&PointInfo>) -> bool {
    match (&last.control, now) {
        (Some(a), Some(b)) => {
            a.interactive
                && !matches!(a.role.as_str(), "Edit" | "Slider" | "Spinner" | "Document")
                && !a.runtime_id.is_empty()
                && a.runtime_id == b.runtime_id
        }
        _ => false,
    }
}

fn is_repeat(
    last: &LastClick,
    kind: &str,
    target: &str,
    at: (i32, i32),
    control: Option<&PointInfo>,
    since: Option<&Change>,
) -> bool {
    if last.kind != kind || last.when.elapsed() > REPEAT_WINDOW || last.share >= NEW_VIEW_SHARE {
        return false;
    }
    // The screen moved on by itself (page finished loading), so this is a new situation.
    if since.is_some_and(|c| c.window_changed || c.share >= 0.10) {
        return false;
    }
    let same_spot =
        (last.at.0 - at.0).abs() <= REPEAT_RADIUS && (last.at.1 - at.1).abs() <= REPEAT_RADIUS;
    // Same name at another place is a retry when the first click did nothing.
    let same_name = last.seen && !target.is_empty() && last.target.eq_ignore_ascii_case(target);
    same_spot || same_name || same_button(last, control)
}

/// Seconds since something was dragged away from this very spot.
fn same_drag(last: Option<&LastDrag>, from: (i32, i32)) -> Option<u64> {
    let l = last?;
    let near = (l.from.0 - from.0).abs() <= REPEAT_RADIUS && (l.from.1 - from.1).abs() <= REPEAT_RADIUS;
    (near && l.when.elapsed() <= DRAG_REPEAT_WINDOW).then(|| l.when.elapsed().as_secs())
}

fn drag_repeat_message(secs: u64) -> String {
    format!(
        "Tidak diseret lagi: objek di titik ini sudah diseret {secs} detik lalu dan layar berubah, jadi kemungkinan besar SUDAH masuk. \
         Di timeline yang panjang, klip pendek cuma selebar beberapa piksel di samping klip panjang. Untuk memastikan, perbesar timeline-nya \
         atau cek tanda di panel media dan total durasi, jangan menyeret ulang. Kalau memang harus diseret lagi, kirim repeat=true."
    )
}

fn repeat_message(last: &LastClick) -> String {
    format!(
        "Tidak diklik lagi: titik ini baru saja diklik {} detik lalu dan kliknya sudah terkirim ({}). \
         Baca screenshot, lalu lanjut ke langkah berikutnya atau beri jawaban final. \
         Kalau tombolnya memang harus ditekan lagi, kirim ulang dengan repeat=true, atau pakai count untuk menekan beberapa kali sekaligus.",
        last.when.elapsed().as_secs(),
        if last.seen { "layar sudah berubah" } else { "belum ada perubahan yang terlihat" }
    )
}

/// Asks before a click on a button that spends money or cannot be undone.
async fn confirm_risky(
    svc: &BackendServices,
    ctx: &Ctx,
    names: &[&str],
    at: (i32, i32),
    label: &str,
) -> Result<(), String> {
    let Some(stem) = names.iter().find_map(|n| line_dsl::irreversible_label(n)) else {
        return Ok(());
    };
    let verdict = SafetyVerdict::NeedsApproval {
        reason: format!("Tombol ini mengandung kata '{stem}'."),
    };
    if approval_gate::check_dsl_with_overlay(
        &svc.guide_overlay, &svc.ui, &verdict, &ctx.access_mode, at, label,
    )
    .await
    {
        return Ok(());
    }
    svc.guide_overlay.hide_pointer();
    Err("Aksi dibatalkan oleh pengguna.".to_string())
}

/// The terminal check before a tool call sees only the window in front at that moment. A step can
/// bring a terminal forward, so look again right before typing.
async fn confirm_terminal(svc: &BackendServices, ctx: &Ctx, text: &str) -> Result<(), String> {
    if ctx.terminal_ok || !system::foreground_accepts_commands() {
        return Ok(());
    }
    if request_user_approval(svc, "desktop_action", "Ketik ke terminal?", text).await {
        Ok(())
    } else {
        Err("Aksi dibatalkan oleh pengguna.".to_string())
    }
}

/// Lets the user finish what they are doing before the mouse moves. If they clicked something, the
/// position we were about to use may be wrong by now.
async fn yield_to_user(ctx: &Ctx) -> Result<(), String> {
    if takeover::wait(ctx.cancel.as_ref()).await? {
        return Err(takeover::SCREEN_MAY_DIFFER.to_string());
    }
    Ok(())
}

async fn info_at(at: (i32, i32)) -> Option<PointInfo> {
    let task = tokio::task::spawn_blocking(move || ui_point::element_at(at.0, at.1));
    tokio::time::timeout(Duration::from_millis(500), task).await.ok()?.ok()?
}

struct Click {
    kind: &'static str,
    at: (i32, i32),
    button: Button,
    count: u32,
    presses: u32,
    mods: Vec<u16>,
    target: String,
    force: bool,
}

async fn click(svc: &BackendServices, ctx: &Ctx, c: Click) -> Result<String, String> {
    let label = match c.kind {
        "right_click" => "Klik kanan",
        "double_click" => "Klik ganda",
        "triple_click" => "Klik tiga kali",
        "middle_click" => "Klik tengah",
        _ => "Klik",
    };
    if !c.force && c.presses == 1 && LAST_CLICK.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        let (now, control) = tokio::join!(probe(), info_at(c.at));
        let last = LAST_CLICK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = last.as_ref() {
            let since = match (&l.after, &now) {
                (Some(a), Some(b)) => Some(a.change_to(b, None, &[], window_area(Some(c.at)))),
                _ => None,
            };
            if is_repeat(l, c.kind, &c.target, c.at, control.as_ref(), since.as_ref()) {
                return Ok(repeat_message(l));
            }
        }
    }

    let (x, y) = c.at;
    let calm_ms = if ctx.in_batch { 45 } else { 110 };
    let mut tries = 0;
    let (watch, before) = loop {
        yield_to_user(ctx).await?;
        svc.guide_overlay.set_pointer_acting(x, y, label);
        blocking(move || {
            input::move_to(x, y);
            Ok(())
        })
        .await?;
        let (calm, watch, before) = tokio::join!(
            tokio::task::spawn_blocking(move || ui_auto::calm_guard_before_click(calm_ms, 6)),
            Watch::start(Some(c.at), ctx.in_batch),
            info_at(c.at),
        );
        if calm.unwrap_or(false) {
            break (watch, before);
        }
        // The cursor moved away under us. Wait for a free mouse and aim again.
        tries += 1;
        if tries == 3 {
            svc.guide_overlay.hide_pointer();
            return Err("Belum diklik: mouse atau keyboard terus dipakai pengguna.".to_string());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let on_name = before.as_ref().filter(|b| b.interactive).map(|b| b.name.clone()).unwrap_or_default();
    if c.button == Button::Left {
        confirm_risky(svc, ctx, &[on_name.as_str(), c.target.as_str()], c.at, &format!("{label} \"{on_name}\"")).await?;
    }
    if ctx.cancelled() {
        return Err("Dihentikan.".to_string());
    }

    let (button, count, presses, mods) = (c.button, c.count, c.presses, c.mods.clone());
    blocking(move || {
        for i in 0..presses {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(130));
            }
            input::click_at(x, y, button, count, &mods)?;
        }
        Ok(())
    })
    .await?;

    let seen = watch.finish(ctx.in_batch, Change::seen).await;
    svc.screen_ring.note_action();

    // Toggles and tabs can switch without a visible difference; the control itself knows.
    let mut state_note = String::new();
    let mut state_changed = false;
    if let Some(b) = before.as_ref().filter(|b| b.interactive && !b.state.is_empty()) {
        if let Some(a) = info_at(c.at).await.filter(|a| a.same_control(b)) {
            state_changed = a.state != b.state;
            state_note = format!(" Status sekarang: {}.", a.state);
        }
    }
    let changed = seen.changed() || state_changed;

    let mut msg = format!("{label} di ({x}, {y})");
    if c.presses > 1 {
        msg.push_str(&format!(" sebanyak {}x", c.presses));
    }
    if let Some(b) = before.as_ref().filter(|b| b.interactive || !b.name.is_empty()) {
        msg.push_str(&format!(" pada {}", b.describe()));
    }
    msg.push_str(". ");
    match seen.change {
        Some(ch) if ch.seen() => msg.push_str(&change_text(&ch)),
        _ if state_changed => msg.push_str(&format!("{CHANGED}: status tombol]")),
        Some(_) if before.as_ref().is_some_and(|b| b.interactive && !b.enabled) => msg.push_str(&format!(
            "{NO_CHANGE}] Tombol ini sedang nonaktif, jadi klik tidak berefek. Penuhi dulu syaratnya, misalnya isi kolom wajib atau pilih objeknya."
        )),
        Some(_) => msg.push_str(&format!(
            "{NO_CHANGE} dalam 1 detik] Kliknya sudah terkirim, jangan diulang di titik yang sama. \
             Mungkin sudah aktif sebelumnya, hasilnya belum tampil, atau titiknya meleset. Cek screenshot; pakai action=look untuk melihat lebih dekat."
        )),
        None => msg.push_str("Hasilnya tidak bisa dicek otomatis, lihat screenshot."),
    }
    msg.push_str(&state_note);
    let other_button =
        !on_name.is_empty() && crate::logic::grounding::label_contradicts(&c.target, &on_name);
    if other_button {
        msg.push_str(&format!(
            " Labelnya berbeda dari target \"{}\": pastikan dari screenshot bahwa ini tombol yang dimaksud.",
            c.target
        ));
    } else if seen.change.is_some_and(|ch| ch.window_changed) {
        // Which window it is follows in the report. It may be the wrong one.
        msg.push_str(" Kliknya sudah terkirim, jangan diulang.");
    } else if state_changed || seen.change.is_some_and(|ch| ch.certain()) {
        msg.push_str(" Klik berhasil, lanjut ke langkah berikutnya.");
    } else if changed {
        msg.push_str(" Kliknya sudah terkirim, jangan diulang. Lihat di screenshot apa yang berubah.");
    }

    if !changed && !c.target.is_empty() && seen.change.is_some() {
        crate::logic::grounding::record_dexter_miss(&c.target);
    }
    *LAST_CLICK.lock().unwrap_or_else(|e| e.into_inner()) = Some(LastClick {
        kind: c.kind,
        target: c.target,
        at: c.at,
        when: Instant::now(),
        seen: changed,
        share: seen.change.map_or(0.0, |ch| if ch.window_changed { 1.0 } else { ch.share }),
        after: seen.after,
        control: before,
    });
    Ok(msg)
}

struct Typing {
    text: String,
    clear: bool,
    replace_all: bool,
    submit: bool,
    at: Option<(i32, i32)>,
    target: String,
}

fn should_paste(text: &str, in_code_editor: bool) -> bool {
    text.chars().count() > 80
        // A typed newline submits chat boxes and forms.
        || text.contains(['\n', '\r', '\t'])
        // Editors close brackets and quotes by themselves, which doubles typed ones.
        || (in_code_editor && text.contains(['(', '[', '{', '"', '\'', '<', '`']))
}

async fn type_text(svc: &BackendServices, ctx: &Ctx, t: Typing) -> Result<String, String> {
    forget_last_click();
    if let Some(at) = t.at {
        yield_to_user(ctx).await?;
        svc.guide_overlay.set_pointer_acting(at.0, at.1, "Mengetik...");
        blocking(move || input::click_at(at.0, at.1, Button::Left, 1, &[])).await?;
        tokio::time::sleep(Duration::from_millis(90)).await;
    }
    confirm_terminal(svc, ctx, &t.text).await?;

    let focus = tokio::task::spawn_blocking(ui_point::focused_element).await.ok().flatten();
    let native_no = {
        let fg = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize };
        ui_auto::is_focused_control_editable(fg) == Some(false)
    };
    if native_no || focus.as_ref().and_then(|f| f.editable) == Some(false) {
        if !t.target.is_empty() {
            crate::logic::grounding::record_dexter_miss(&t.target);
        }
        return Err(format!(
            "Teks belum diketik: yang terfokus {} dan tidak menerima teks. Klik kolomnya dulu, atau panggil screen_inspect lalu type dengan elem_id kolom Edit.",
            focus.map(|f| f.describe()).unwrap_or_else(|| "bukan kolom teks".to_string())
        ));
    }
    if focus.as_ref().is_some_and(|f| f.password) {
        let verdict = SafetyVerdict::NeedsApproval { reason: "Kolom kata sandi.".to_string() };
        let at = t.at.unwrap_or_else(|| focus.as_ref().map(|f| (f.rect.0, f.rect.1)).unwrap_or_default());
        let ok = approval_gate::check_dsl_with_overlay(
            &svc.guide_overlay, &svc.ui, &verdict, &ctx.access_mode, at, "Isi kolom kata sandi",
        )
        .await;
        if !ok {
            return Err("Aksi dibatalkan oleh pengguna.".to_string());
        }
    }
    if t.clear && !t.replace_all {
        let long = tokio::task::spawn_blocking(|| ui_point::focused_text_is_long(600)).await.unwrap_or(false);
        if long {
            return Err("Teks belum diketik: kolom ini berisi dokumen panjang dan clear=true akan menghapus semuanya. Pakai clear=false untuk menyisipkan di posisi kursor, atau replace_all=true kalau pengguna memang minta seluruh isinya diganti.".to_string());
        }
    }

    let watch = Watch::start(t.at, ctx.in_batch).await;
    let (stem, _) = system::foreground_app();
    let paste = should_paste(&t.text, crate::logic::app_guide::is_code_editor(&stem));
    let (text, clear, self_hwnd) = (t.text.clone(), t.clear || t.replace_all, svc.ui.get_hwnd());
    blocking(move || {
        if clear {
            input::send_keys("ctrl+a", 1)?;
            std::thread::sleep(Duration::from_millis(35));
            input::send_keys("backspace", 1)?;
            std::thread::sleep(Duration::from_millis(35));
        }
        if text.is_empty() {
            Ok(())
        } else if paste {
            win::paste_text_keep_clipboard(&text, self_hwnd)
        } else {
            ui_auto::type_text_paced(&text)
        }
    })
    .await?;

    // One letter changes only a few cells, so any change will do here.
    let seen = watch.finish(ctx.in_batch, |c| c.near + c.far >= 3 || c.window_changed).await;
    svc.screen_ring.note_action();
    let typed = t.text.clone();
    let read_back = if typed.trim().is_empty() {
        Some(true)
    } else {
        tokio::task::spawn_blocking(move || ui_point::typed_text_arrived(&typed)).await.ok().flatten()
    };
    let pixels = seen.change.map(|c| c.near + c.far >= 3 || c.window_changed);
    let into = focus
        .as_ref()
        .filter(|f| f.interactive || f.role == "Document")
        .map(|f| {
            let mut plain = f.clone();
            plain.state.clear();
            format!(" ke {}", plain.describe())
        })
        .unwrap_or_default();
    let shown: String = t.text.chars().take(80).collect();

    let arrived = match (read_back, pixels) {
        (Some(true), _) => true,
        (_, Some(p)) => p,
        // Neither check is available: a field we know takes text is good enough.
        (_, None) => focus.as_ref().and_then(|f| f.editable) == Some(true),
    };
    if !arrived {
        if !t.target.is_empty() {
            crate::logic::grounding::record_dexter_miss(&t.target);
        }
        return Ok(format!(
            "Teks '{shown}' sudah dikirim{into}, tetapi belum terlihat masuk. {NO_CHANGE}] {}Jangan langsung mengetik ulang: cek screenshot dulu. Kalau kolomnya masih kosong, pilih kolom Edit lewat screen_inspect.",
            if t.submit { "Enter belum ditekan. " } else { "" }
        ));
    }
    let mut msg = format!(
        "Mengetik '{shown}'{into}. {CHANGED}: {}]",
        if read_back == Some(true) { "teks terbaca di kolomnya" } else { "teks tampil" }
    );
    if t.submit {
        if ctx.cancelled() {
            return Err("Dihentikan sebelum Enter.".to_string());
        }
        let watch = Watch::start(t.at, true).await;
        blocking(|| input::send_keys("enter", 1)).await?;
        let after = watch.finish(ctx.in_batch, Change::seen).await;
        svc.screen_ring.note_action();
        msg.push_str(" Enter ditekan");
        msg.push_str(match after.change {
            Some(c) if c.seen() => " dan layar merespons.",
            _ => ".",
        });
    }
    Ok(msg)
}

fn arg_i32(args: &Map<String, Value>, key: &str) -> Option<i32> {
    let v = args.get(key)?;
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f.round() as i64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()).map(|f| f.round() as i64))
        .map(|n| n as i32)
}

fn arg_bool(args: &Map<String, Value>, keys: &[&str]) -> bool {
    keys.iter().filter_map(|k| args.get(*k)).any(|v| {
        v.as_bool().unwrap_or_else(|| v.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case("true")))
    })
}

fn arg_str(args: &Map<String, Value>, key: &str) -> String {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
}

/// `x`/`y` in pixels, or `norm_x`/`norm_y` relative to the last screenshot or close-up.
fn point_arg(svc: &BackendServices, args: &Map<String, Value>, prefix: &str) -> Option<(i32, i32)> {
    if let (Some(x), Some(y)) = (arg_i32(args, &format!("{prefix}x")), arg_i32(args, &format!("{prefix}y"))) {
        return Some((x, y));
    }
    let nx = arg_i32(args, &format!("{prefix}norm_x"))?;
    let ny = arg_i32(args, &format!("{prefix}norm_y"))?;
    let area = arg_bool(args, &["on_closeup"])
        .then(|| svc.screen_ring.closeup_rect())
        .flatten()
        .unwrap_or_else(|| svc.screen_ring.view_rect());
    map_norm1000_to_screen_px(nx as i64, ny as i64, area)
}

fn inside(area: (i32, i32, i32, i32), p: (i32, i32)) -> bool {
    p.0 >= area.0 && p.1 >= area.1 && p.0 < area.0 + area.2 && p.1 < area.1 + area.3
}

enum Spot {
    At((i32, i32)),
    /// Listed but scrolled out of view: only UI Automation can press it.
    Hidden(ElementEntry),
}

/// Finds item `id` of the list the model saw, at its current position.
async fn locate_element(svc: &BackendServices, table: &ElementTable, id: u32) -> Result<Spot, String> {
    let entry = table.find_by_id(id).cloned().ok_or_else(|| {
        format!("Elemen #{id} tidak ada di daftar terakhir. Panggil screen_inspect untuk daftar terbaru.")
    })?;
    let probe_entry = entry.clone();
    let located = tokio::task::spawn_blocking(move || ui_point::refresh_element(&probe_entry))
        .await
        .unwrap_or(Located::Unknown);
    let entry = match located {
        Located::Here(e) => e,
        Located::Unknown => entry,
        Located::Gone => {
            return Err(format!(
                "Elemen #{id} \"{}\" sudah tidak ada di layar. Panggil screen_inspect untuk daftar terbaru.",
                entry.name
            ))
        }
    };
    if entry.hwnd != 0 {
        let hwnd = entry.hwnd;
        let fg = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize };
        if fg != hwnd {
            let _ = tokio::task::spawn_blocking(move || win::focus_hwnd(hwnd)).await;
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    }
    if inside(svc.screen_ring.view_rect(), (entry.cx, entry.cy)) {
        Ok(Spot::At((entry.cx, entry.cy)))
    } else {
        Ok(Spot::Hidden(entry))
    }
}

/// Where the action goes: an element number, coordinates, or a description.
async fn find_spot(
    svc: &BackendServices,
    args: &Map<String, Value>,
    prefix: &str,
    for_typing: bool,
) -> Result<Option<Spot>, String> {
    let target = arg_str(args, &format!("{prefix}target"));
    let id = if prefix.is_empty() { arg_i32(args, "elem_id").unwrap_or(0).max(0) as u32 } else { 0 };
    let id = if id > 0 { id } else { parse_hash_elem_id(&target).unwrap_or(0) };
    if id > 0 {
        let table = ui_auto::shown_element_table().ok_or_else(|| {
            "Belum ada daftar elemen. Panggil screen_inspect dulu, atau pakai norm_x/norm_y.".to_string()
        })?;
        return locate_element(svc, &table, id).await.map(Some);
    }
    if let Some(p) = point_arg(svc, args, prefix) {
        return Ok(Some(Spot::At(p)));
    }
    if target.is_empty() {
        return Ok(None);
    }
    if for_typing {
        let table = tokio::task::spawn_blocking(|| ui_auto::capture_element_table(None, 300))
            .await
            .unwrap_or_default();
        svc.screen_ring.update_uia_hash(table.hash);
        if let Some(hit) = crate::logic::grounding::match_uia_edit_target(&target, &table) {
            crate::backend::logfile::append(&format!(
                "[grounding] tier=1 source={} query={target:?} xy=({},{}) conf={:.2}",
                hit.source, hit.x, hit.y, hit.confidence
            ));
            return Ok(Some(Spot::At((hit.x, hit.y))));
        }
    }
    // The words next to a field are its label. The field itself is what gets clicked.
    let query = if for_typing { format!("kolom {target}") } else { target.clone() };
    match resolve_target_with_svc(svc, &query, &ElementTable::default()).await {
        Some(hit) => Ok(Some(Spot::At((hit.x, hit.y)))),
        None => {
            svc.guide_overlay.hide_pointer();
            let near = screen_reader::last().map(|s| screen_reader::similar(&s.lines, &target)).unwrap_or_default();
            let hint = if near.is_empty() {
                String::new()
            } else {
                format!(" Teks yang mirip: {}.", screen_reader::passage(&near.iter().map(String::as_str).collect::<Vec<_>>(), 300))
            };
            Err(format!(
                "Target '{target}' tidak ditemukan di layar.{hint} Pakai teks persis dari daftar teks layar, atau kirim norm_x/norm_y. Kalau memang belum tampil, buka menunya atau scroll dulu."
            ))
        }
    }
}

async fn drag_path(svc: &BackendServices, args: &Map<String, Value>) -> Result<Vec<(i32, i32)>, String> {
    if let Some(points) = args.get("path").and_then(|v| v.as_array()) {
        let path: Vec<(i32, i32)> = points
            .iter()
            .filter_map(|p| {
                let (nx, ny) = match p {
                    Value::Array(xy) => (xy.first()?.as_f64()?, xy.get(1)?.as_f64()?),
                    Value::Object(o) => (
                        o.get("norm_x").or_else(|| o.get("x"))?.as_f64()?,
                        o.get("norm_y").or_else(|| o.get("y"))?.as_f64()?,
                    ),
                    _ => return None,
                };
                map_norm1000_to_screen_px(nx.round() as i64, ny.round() as i64, svc.screen_ring.view_rect())
            })
            .take(60)
            .collect();
        if path.len() >= 2 {
            return Ok(path);
        }
    }
    let need = || "drag membutuhkan titik awal (norm_x/norm_y atau target) dan tujuan (to_norm_x/to_norm_y atau to_target).".to_string();
    let Some(Spot::At(from)) = find_spot(svc, args, "", false).await? else {
        return Err(need());
    };
    let Some(Spot::At(to)) = find_spot(svc, args, "to_", false).await? else {
        return Err(need());
    };
    Ok(vec![from, to])
}

/// A sharp crop, so the model can read small labels without zooming the user's app.
async fn look(svc: &BackendServices, args: &Map<String, Value>) -> Result<String, String> {
    let view = svc.screen_ring.view_rect();
    let center = match find_spot(svc, args, "", false).await? {
        Some(Spot::At(p)) => p,
        _ => (view.0 + view.2 / 2, view.1 + view.3 / 2),
    };
    let share = match arg_str(args, "size").as_str() {
        "small" | "kecil" => 0.18,
        "large" | "besar" => 0.55,
        _ => 0.34,
    };
    let area = closeup_area(view, center, share);
    let ring = Arc::clone(&svc.screen_ring);
    let frame = tokio::task::spawn_blocking(move || ring.capture_closeup(area, 1400))
        .await
        .ok()
        .flatten()
        .ok_or_else(|| "Potongan layar tidak bisa diambil.".to_string())?;
    let norm = |v: i32, o: i32, span: i32| ((v - o) as f64 * 1000.0 / span.max(1) as f64).round() as i32;
    let msg = format!(
        "Potongan layar yang diperbesar dilampirkan (norm_x {}-{}, norm_y {}-{} di layar penuh). Aplikasi pengguna tidak diubah. \
         Untuk mengklik sesuatu di potongan ini, kirim norm_x/norm_y 0..1000 relatif ke potongan dengan on_closeup=true.",
        norm(frame.screen_x, view.0, view.2),
        norm(frame.screen_x + frame.screen_w, view.0, view.2),
        norm(frame.screen_y, view.1, view.3),
        norm(frame.screen_y + frame.screen_h, view.1, view.3),
    );
    svc.screen_ring.set_pending_closeup(frame);
    Ok(msg)
}

fn closeup_area(view: (i32, i32, i32, i32), center: (i32, i32), share: f64) -> (i32, i32, i32, i32) {
    let w = ((view.2 as f64 * share) as i32).clamp(1, view.2);
    let h = ((view.3 as f64 * share) as i32).clamp(1, view.3);
    let x = (center.0 - w / 2).clamp(view.0, view.0 + view.2 - w);
    let y = (center.1 - h / 2).clamp(view.1, view.1 + view.3 - h);
    (x, y, w, h)
}

/// Tells a playing video from a loading page: a large area that changes in every sample. A spinner
/// or a progress bar is small, so waiting for an export still works.
#[derive(Default)]
struct Playing {
    samples: u32,
    area: Option<Area>,
}

impl Playing {
    const SAMPLES: u32 = 8;

    fn goes_on(&mut self, step: &Change, window: Option<Area>) -> bool {
        let Some(a) = step.area.filter(|_| step.seen()) else {
            *self = Self::default();
            return false;
        };
        let size = |r: Area| r.2 as i64 * r.3 as i64;
        let common = |a: Area, b: Area| {
            let (l, t) = (a.0.max(b.0), a.1.max(b.1));
            let (r, d) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
            (l, t, (r - l).max(0), (d - t).max(0))
        };
        let stays = self.area.is_none_or(|p| size(common(p, a)) * 2 >= size(p).min(size(a)));
        self.samples = if stays { self.samples + 1 } else { 1 };
        self.area = Some(a);
        let window = window.map_or(1920 * 1080, size).max(1);
        self.samples >= Self::SAMPLES && size(a) * 100 >= window * 8
    }
}

/// Waits for an export, render or page load instead of polling with clicks.
async fn wait(ctx: &Ctx, args: &Map<String, Value>) -> Result<String, String> {
    let until = arg_str(args, "until").to_ascii_lowercase();
    let amount = arg_i32(args, "amount").unwrap_or(0).max(0) as u64;
    if !matches!(until.as_str(), "stable" | "change") {
        let ms = if amount == 0 { 300 } else { amount.min(5_000) };
        tokio::time::sleep(Duration::from_millis(ms)).await;
        return Ok(format!("Menunggu {ms} ms."));
    }
    let limit = Duration::from_millis(if amount == 0 { 10_000 } else { amount.min(MAX_WAIT_MS) });
    let start = Instant::now();
    let Some(first) = probe().await else {
        return Err("Layar tidak bisa dibaca.".to_string());
    };
    let area = window_area(None);
    let (mut last, mut quiet_since) = (first.clone(), Instant::now());
    let mut playing = Playing::default();
    while start.elapsed() < limit {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if ctx.cancelled() {
            return Err("Dihentikan.".to_string());
        }
        let Some(now) = probe().await else { continue };
        let secs = start.elapsed().as_secs_f32();
        if until == "change" && first.change_to(&now, None, &[], area).seen() {
            return Ok(format!("{CHANGED}] setelah {secs:.1} detik."));
        }
        let step = last.change_to(&now, None, &[], area);
        if until == "stable" && playing.goes_on(&step, area) {
            return Ok(
                "Halamannya sudah tampil. Yang masih bergerak itu video, iklan, atau animasi, jadi layar tidak akan pernah tenang. \
                 Jangan menunggu lagi: lanjut ke langkah berikutnya atau jawab."
                    .to_string(),
            );
        }
        if step.seen() {
            quiet_since = Instant::now();
        } else if until == "stable" && quiet_since.elapsed() >= Duration::from_millis(900) {
            return Ok(format!("Layar sudah tenang setelah {secs:.1} detik."));
        }
        last = now;
    }
    Ok(format!(
        "Sudah menunggu {} detik dan {}. Cek screenshot; kalau prosesnya masih jalan, tunggu lagi.",
        limit.as_secs(),
        if until == "change" { "belum ada perubahan" } else { "layar masih bergerak" }
    ))
}

/// Waits until the screen stops changing, e.g. while an app opens.
pub(crate) async fn settle(limit: Duration) {
    let start = Instant::now();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let Some(mut last) = probe().await else { return };
    let mut quiet = 0;
    while start.elapsed() < limit && quiet < 2 {
        tokio::time::sleep(Duration::from_millis(110)).await;
        let Some(now) = probe().await else { return };
        quiet = if last.change_to(&now, None, &[], window_area(None)).seen() { 0 } else { quiet + 1 };
        last = now;
    }
}

fn instant_action(act: &str) -> Option<InstantDesktopAction> {
    use InstantDesktopAction as I;
    Some(match act {
        "zoom_in" => I::ZoomIn,
        "zoom_out" => I::ZoomOut,
        "zoom_reset" => I::ZoomReset,
        "next_tab" => I::NextTab,
        "prev_tab" => I::PrevTab,
        "new_tab" => I::NewTab,
        "close_tab" => I::CloseTab,
        "back" => I::NavBack,
        "forward" => I::NavForward,
        "reload" => I::Reload,
        "find" => I::FindInPage,
        "maximize" | "full_screen" | "fullscreen" => I::MaximizeWindow,
        "minimize" => I::MinimizeWindow,
        "restore" | "unmaximize" => I::RestoreWindow,
        _ => return None,
    })
}

async fn run_one(svc: &BackendServices, ctx: &Ctx, args: &Map<String, Value>) -> Result<String, String> {
    #[cfg(test)]
    tests::only_in_a_test_window(args)?;
    let mut act = arg_str(args, "action").to_ascii_lowercase().replace(['-', ' '], "_");
    act = match act.as_str() {
        "tap" | "left_click" | "click_xy" => "click",
        "double_click_xy" | "dblclick" => "double_click",
        "select_line" => "triple_click",
        "move" | "mouse_move" => "hover",
        "long_press" | "press_and_hold" => "hold",
        "drag_and_drop" | "swipe" => "drag",
        "hotkey" | "shortcut" | "press_key" => "key",
        "input" | "write" | "type_text" => "type",
        "zoom" | "zoom_view" | "closeup" | "inspect" => "look",
        "sleep" => "wait",
        other => other,
    }
    .to_string();
    if act == "press" && !arg_str(args, "key").is_empty() {
        act = "key".to_string();
    }

    if act == "back" {
        if let Some(done) = leave_opened_window(svc, ctx).await? {
            return Ok(done);
        }
        let (stem, _) = system::foreground_app();
        if !goes_back_with_alt_left(&stem) {
            return leave_with_escape(svc, ctx).await;
        }
    }
    if let Some(instant) = instant_action(&act) {
        yield_to_user(ctx).await?;
        *locked(&SCROLLED) = None;
        forget_last_click();
        let watch = Watch::start(None, true).await;
        let msg = execute_instant_desktop_action_inner(svc, &instant, true)?;
        let _ = watch.finish(ctx.in_batch, Change::seen).await;
        svc.screen_ring.note_action();
        return Ok(msg);
    }

    if !matches!(act.as_str(), "wait" | "look") {
        yield_to_user(ctx).await?;
    }
    if !matches!(act.as_str(), "scroll" | "look" | "wait" | "hover") {
        *locked(&SCROLLED) = None;
    }

    let mods = input::parse_modifiers(&match args.get("modifiers") {
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join("+"),
        _ => arg_str(args, "modifiers"),
    })?;
    let target = arg_str(args, "target");
    let presses = arg_i32(args, "count").unwrap_or(1).clamp(1, 30) as u32;

    match act.as_str() {
        "wait" => wait(ctx, args).await,
        "look" => look(svc, args).await,
        "click" | "press" | "double_click" | "triple_click" | "right_click" | "middle_click" => {
            let (kind, button, count): (&'static str, Button, u32) = match act.as_str() {
                "double_click" => ("double_click", Button::Left, 2),
                "triple_click" => ("triple_click", Button::Left, 3),
                "right_click" => ("right_click", Button::Right, 1),
                "middle_click" => ("middle_click", Button::Middle, 1),
                _ => ("click", Button::Left, 1),
            };
            match find_spot(svc, args, "", false).await? {
                Some(Spot::At(at)) => {
                    let force = arg_bool(args, &["repeat", "force"]);
                    click(svc, ctx, Click { kind, at, button, count, presses, mods, target, force }).await
                }
                Some(Spot::Hidden(el)) => {
                    confirm_risky(svc, ctx, &[&el.name], (el.cx, el.cy), &format!("Tekan \"{}\"", el.name)).await?;
                    let name = el.name.clone();
                    let watch = Watch::start(None, ctx.in_batch).await;
                    let how = blocking(move || ui_auto::bg_press_element(&el)).await.map_err(|e| {
                        format!("\"{name}\" ada di luar layar ({e}) Scroll dulu sampai terlihat.")
                    })?;
                    let seen = watch.finish(ctx.in_batch, Change::seen).await;
                    svc.screen_ring.note_action();
                    Ok(match seen.change {
                        Some(c) if c.seen() => format!("\"{name}\": {how} {}", change_text(&c)),
                        _ => format!("\"{name}\": {how} {NO_CHANGE}] Jangan diulang, cek screenshot."),
                    })
                }
                None => Err(format!("{act} membutuhkan norm_x/norm_y, target, atau elem_id.")),
            }
        }
        "hover" => {
            forget_last_click();
            let Some(Spot::At(at)) = find_spot(svc, args, "", false).await? else {
                return Err("hover membutuhkan norm_x/norm_y, target, atau elem_id yang terlihat di layar.".to_string());
            };
            let before = probe().await;
            svc.guide_overlay.set_pointer_acting(at.0, at.1, "Arahkan kursor");
            blocking(move || {
                input::move_to(at.0, at.1);
                Ok(())
            })
            .await?;
            let seen = Watch { before, moving: Vec::new(), at: Some(at), area: window_area(Some(at)) }
                .finish(ctx.in_batch, Change::seen)
                .await;
            svc.screen_ring.note_action();
            Ok(match seen.change {
                Some(c) if c.seen() => format!("Kursor di ({}, {}). {}", at.0, at.1, change_text(&c)),
                _ => format!("Kursor di ({}, {}). Tidak ada submenu atau tooltip yang muncul.", at.0, at.1),
            })
        }
        "hold" => {
            forget_last_click();
            let Some(Spot::At(at)) = find_spot(svc, args, "", false).await? else {
                return Err("hold membutuhkan norm_x/norm_y, target, atau elem_id.".to_string());
            };
            let ms = arg_i32(args, "amount").unwrap_or(700).max(0) as u64;
            svc.guide_overlay.set_pointer_acting(at.0, at.1, "Tahan klik");
            let watch = Watch::start(Some(at), ctx.in_batch).await;
            blocking(move || input::hold_at(at.0, at.1, ms, &mods)).await?;
            let seen = watch.finish(ctx.in_batch, Change::seen).await;
            svc.screen_ring.note_action();
            Ok(format!("Menahan klik di ({}, {}). {}", at.0, at.1, plain_result(&seen)))
        }
        "drag" => {
            forget_last_click();
            let path = drag_path(svc, args).await?;
            let (from, to) = (path[0], path[path.len() - 1]);
            if !arg_bool(args, &["repeat", "force"]) {
                if let Some(secs) = same_drag(locked(&LAST_DRAG).as_ref(), from) {
                    return Ok(drag_repeat_message(secs));
                }
            }
            yield_to_user(ctx).await?;
            svc.guide_overlay.set_pointer_acting(from.0, from.1, "Seret");
            let ms = arg_i32(args, "amount").filter(|v| *v > 0).map(|v| v as u64);
            let watch = Watch::start(Some(to), ctx.in_batch).await;
            blocking(move || input::drag(&path, &mods, ms)).await?;
            let seen = watch.finish(ctx.in_batch, Change::seen).await;
            svc.screen_ring.note_action();
            *locked(&LAST_DRAG) = seen.changed().then(|| LastDrag { from, when: Instant::now() });
            Ok(format!(
                "Menyeret dari ({}, {}) ke ({}, {}). {}",
                from.0, from.1, to.0, to.1, plain_result(&seen)
            ))
        }
        "scroll" => {
            forget_last_click();
            let dir = match arg_str(args, "dir").to_ascii_lowercase().as_str() {
                "up" | "atas" => "up",
                "left" | "kiri" => "left",
                "right" | "kanan" => "right",
                _ => "down",
            };
            let amount = arg_i32(args, "amount").unwrap_or(5).clamp(1, 60);
            if scroll_turns(dir) > MAX_SCROLL_TURNS && !arg_bool(args, &["repeat", "force"]) {
                return Ok(format!(
                    "Tidak digulir lagi. {NO_CHANGE}] Kamu sudah bolak-balik di halaman ini, jadi semua bagiannya sudah terlihat. \
                     Teksnya ada di hasil scroll sebelumnya. Jawab sekarang dari teks dan gambar itu, atau katakan apa yang tidak ada."
                ));
            }
            if let Some(Spot::At(p)) = find_spot(svc, args, "", false).await? {
                input::move_to(p.0, p.1);
            } else {
                center_cursor_if_outside(svc);
            }
            svc.guide_overlay.set_pointer_scrolling_here(dir, amount);
            let watch = Watch::start(None, ctx.in_batch).await;
            let mut left = (amount as f32 * 1.25).round().max(1.0) as u32;
            if dir == "down" && mods.is_empty() {
                let step = notches_per_screen(window_area(None).map_or(1000, |a| a.3), foreground_dpi());
                let mut screens = 1;
                while left > step && screens < MAX_SCREENS_PER_SCROLL {
                    blocking(move || input::wheel("down", step as f32 / 5.0, &[])).await?;
                    left -= step;
                    screens += 1;
                    settle(Duration::from_millis(600)).await;
                    let before = screen_reader::last();
                    let Some(now) = screen_reader::read(svc).await else { break };
                    let stuck = before.as_ref().is_some_and(|b| Arc::ptr_eq(b, &now));
                    if let Some(log) = locked(&SCROLLED).as_mut() {
                        if let Some(b) = before.filter(|_| log.known.is_empty()) {
                            log.note(&b);
                        }
                        log.note(&now);
                    }
                    if stuck {
                        left = 1;
                        break;
                    }
                    if takeover::paused() || ctx.cancelled() {
                        break;
                    }
                }
                left = left.min(step);
            }
            blocking(move || input::wheel(dir, left as f32 / 5.0, &mods)).await?;
            let seen = watch.finish(ctx.in_batch, Change::seen).await;
            svc.screen_ring.note_action();
            Ok(match seen.change {
                Some(c) if !c.seen() => format!(
                    "Scroll {dir} {amount}. {NO_CHANGE}] Kemungkinan sudah mentok, atau kursor bukan di panel yang bisa digulir (kirim norm_x/norm_y panelnya)."
                ),
                _ => format!("Scroll {dir} {amount}. {CHANGED}]"),
            })
        }
        "key" => {
            forget_last_click();
            let key = arg_str(args, "key");
            let chords = input::parse_sequence(&key)?;
            if chords.iter().any(|c| c.enters_text()) {
                confirm_terminal(svc, ctx, &format!("Tombol: {key}")).await?;
            }
            let (stem, title) = system::foreground_app();
            if chords.iter().any(|c| line_dsl::is_destructive_key(&c.canonical(), &stem)) {
                let verdict = SafetyVerdict::CountdownConfirm {
                    label: format!("Tekan {key}"),
                    reason: format!("'{key}' bisa menutup atau menghapus sesuatu."),
                    secs: 10,
                    auto_confirm: false,
                };
                let at = {
                    let v = svc.screen_ring.view_rect();
                    (v.0 + v.2 / 2, v.1 + v.3 / 2)
                };
                if !approval_gate::check_dsl_with_overlay(
                    &svc.guide_overlay, &svc.ui, &verdict, &ctx.access_mode, at, &format!("Tekan {key}"),
                )
                .await
                {
                    return Err("Aksi dibatalkan oleh pengguna.".to_string());
                }
            }
            svc.guide_overlay.set_pointer_thinking_here(format!("Tombol {key}"));
            let watch = Watch::start(None, ctx.in_batch).await;
            let spec = key.clone();
            blocking(move || input::send_keys(&spec, presses)).await?;
            let seen = watch.finish(ctx.in_batch, |c| c.near + c.far >= 3 || c.window_changed).await;
            svc.screen_ring.note_action();
            let times = if presses > 1 { format!(" {presses}x") } else { String::new() };
            let title: String = title.chars().take(50).collect();
            Ok(match seen.change {
                Some(c) if c.near + c.far >= 3 || c.window_changed => {
                    format!("Tombol '{key}'{times} dikirim ke \"{title}\". {}", change_text(&c))
                }
                _ => format!(
                    "Tombol '{key}'{times} dikirim ke \"{title}\". Tidak ada perubahan yang terlihat; itu wajar untuk salin dan simpan."
                ),
            })
        }
        "type" => {
            let spot = find_spot(svc, args, "", true).await?;
            let at = match spot {
                Some(Spot::At(p)) => Some(p),
                Some(Spot::Hidden(el)) => {
                    blocking(move || ui_auto::bg_focus_element(&el)).await?;
                    None
                }
                None => None,
            };
            type_text(
                svc,
                ctx,
                Typing {
                    text: args.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    clear: arg_bool(args, &["clear"]),
                    replace_all: arg_bool(args, &["replace_all"]),
                    submit: arg_bool(args, &["submit", "press_enter", "enter"]),
                    at,
                    target,
                },
            )
            .await
        }
        "focus" => match find_spot(svc, args, "", true).await? {
            Some(Spot::At(at)) => {
                click(svc, ctx, Click {
                    kind: "click", at, button: Button::Left, count: 1, presses: 1, mods, target, force: false,
                })
                .await
            }
            Some(Spot::Hidden(el)) => blocking(move || ui_auto::bg_focus_element(&el)).await,
            None => Err("focus membutuhkan norm_x/norm_y, target, atau elem_id.".to_string()),
        },
        _ => Err(format!("action desktop_action '{act}' tidak dikenali.")),
    }
}

/// Notes the direction and returns how often it has turned around on this page.
fn scroll_turns(dir: &str) -> u32 {
    let mut log = locked(&SCROLLED);
    let log = log.get_or_insert_with(ScrollLog::default);
    if !log.dir.is_empty() && log.dir != dir {
        log.turns += 1;
    }
    log.dir = dir.to_string();
    log.turns
}

fn goes_back_with_alt_left(stem: &str) -> bool {
    system::is_browser_stem(stem) || stem == "explorer"
}

/// Closes the window an earlier step opened. That is the way out of a wrong turn in every program,
/// with or without a back button.
async fn leave_opened_window(svc: &BackendServices, ctx: &Ctx) -> Result<Option<String>, String> {
    let last = {
        let mut opened = locked(&OPENED);
        opened.retain(|(w, _)| open_windows::exists(*w));
        opened.last().copied()
    };
    let Some((window, home)) = last else { return Ok(None) };
    yield_to_user(ctx).await?;
    let name = Desktop::now().get(window).map(|w| w.name()).unwrap_or_else(|| "jendela tadi".to_string());
    open_windows::ask_to_close(window);
    let start = Instant::now();
    while open_windows::exists(window) && start.elapsed() < Duration::from_millis(1_500) {
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    svc.screen_ring.note_action();
    if open_windows::exists(window) {
        return Ok(Some(format!(
            "Jendela {name} diminta menutup tetapi masih terbuka. {NO_CHANGE}] Mungkin ada pertanyaan simpan; lihat screenshot."
        )));
    }
    locked(&OPENED).retain(|(w, _)| *w != window);
    let _ = tokio::task::spawn_blocking(move || win::focus_hwnd(home)).await;
    settle(Duration::from_millis(700)).await;
    Ok(Some(format!("Jendela {name} ditutup, kembali ke jendela sebelumnya. {CHANGED}]")))
}

async fn leave_with_escape(svc: &BackendServices, ctx: &Ctx) -> Result<String, String> {
    yield_to_user(ctx).await?;
    forget_last_click();
    let watch = Watch::start(None, ctx.in_batch).await;
    blocking(|| input::send_keys("escape", 1)).await?;
    let seen = watch.finish(ctx.in_batch, Change::seen).await;
    svc.screen_ring.note_action();
    Ok(match seen.change {
        Some(c) if c.seen() => format!("Kembali dengan Esc. {}", change_text(&c)),
        _ => format!(
            "Esc tidak berpengaruh. {NO_CHANGE}] Cari tombol kembali, Selesai, atau X di pojok tampilan ini, atau pindah jendela dengan list_windows lalu focus_window."
        ),
    })
}

fn plain_result(seen: &Seen) -> String {
    match seen.change {
        Some(c) if c.seen() => change_text(&c),
        Some(_) => format!("{NO_CHANGE}] Cek screenshot sebelum mencoba lagi."),
        None => String::new(),
    }
}

/// The wheel goes to whatever is under the cursor, which may be another window.
fn center_cursor_if_outside(svc: &BackendServices) {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetWindowRect};
    let _px = crate::backend::screen_ring::PhysicalPixels::enter();
    let v = svc.screen_ring.view_rect();
    let mut area = v;
    unsafe {
        let fg: HWND = GetForegroundWindow();
        let mut r = RECT::default();
        if !fg.0.is_null() && GetWindowRect(fg, &mut r).is_ok() && r.right - r.left > 200 && r.bottom - r.top > 150 {
            area = (r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
        let mut p = POINT::default();
        let usable = (area.0 + 20, area.1 + 60, area.2 - 40, area.3 - 80);
        if GetCursorPos(&mut p).is_err() || !inside(usable, (p.x, p.y)) {
            input::move_to(area.0 + area.2 / 2, area.1 + area.3 / 2);
        }
    }
}

/// Entry point for the `desktop_action` tool.
pub(crate) async fn run(
    svc: &BackendServices,
    args: &Map<String, Value>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<String, String> {
    let _hands = takeover::watch(svc);
    let act = arg_str(args, "action").to_ascii_lowercase();
    if matches!(act.as_str(), "look" | "wait") {
        return run_steps(svc, args, cancel).await;
    }
    // Pages also change by themselves. Start from what is there now, not from what the model saw.
    let text_before = screen_reader::read(svc).await;
    let desktop_before = Desktop::now();
    let nothing_on_top = |d: &Desktop| d.get(d.front).is_some_and(|w| w.is_main() && w.rect.2 as i64 * w.rect.3 as i64 >= 400_000);
    if let Some(s) = text_before.as_ref().filter(|_| nothing_on_top(&desktop_before)) {
        screen_reader::note_uncovered(s);
    }
    let res = run_steps(svc, args, cancel).await;
    release_memory_later();
    if takeover::stopped() {
        return res;
    }

    let desktop = Desktop::now();
    locked(&OPENED).extend(desktop.opened_since(&desktop_before).iter().map(|w| (w.hwnd, desktop_before.front)));
    let mut report = desktop.describe_change(&desktop_before);
    let text_after = screen_reader::read(svc).await;
    if let (Some(before), Some(after)) = (&text_before, &text_after) {
        let words = match locked(&SCROLLED).as_mut() {
            Some(log) if act == "scroll" => scroll_report(log, before, after),
            _ => screen_reader::describe_change(before, after),
        };
        if nothing_on_top(&desktop) {
            let hidden = screen_reader::gone_since_menu(before, after);
            if !hidden.is_empty() {
                report.push(' ');
                report.push_str(&hidden);
            }
        }
        if !words.is_empty() {
            report.push(' ');
            report.push_str(&words);
        }
    }
    let report = report.trim();
    if report.is_empty() {
        return res;
    }
    match res {
        Ok(m) => Ok(format!("{m} {report}")),
        Err(e) => Err(format!("{e} {report}")),
    }
}

/// Text that scrolled into view. It stays in the conversation, while old screenshots are dropped.
fn scroll_report(
    log: &mut ScrollLog,
    before: &screen_reader::Screen,
    after: &screen_reader::Screen,
) -> String {
    if log.known.is_empty() {
        log.note(before);
    }
    log.note(after);
    let fresh = std::mem::take(&mut log.fresh);
    if fresh.is_empty() {
        return "Tidak ada teks baru: bagian ini sudah pernah terlihat.".to_string();
    }
    let lines: Vec<&str> = fresh.iter().map(String::as_str).collect();
    format!("Teks yang terbaca dari atas ke bawah: {}", screen_reader::passage(&lines, 3_600))
}

fn foreground_dpi() -> u32 {
    use windows::Win32::UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::GetForegroundWindow};
    unsafe { GetDpiForWindow(GetForegroundWindow()) }
}

/// Drops the screen-sized buffer and the remembered click once the agent has been quiet for a while.
fn release_memory_later() {
    static LATEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mine = LATEST.fetch_add(1, Ordering::Relaxed) + 1;
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(45)).await;
        if LATEST.load(Ordering::Relaxed) == mine {
            forget_last_click();
            Probe::release_buffer();
        }
    });
}

async fn run_steps(
    svc: &BackendServices,
    args: &Map<String, Value>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<String, String> {
    let _mouse = MOUSE.lock().await;
    svc.guide_overlay.ensure_window_started(svc.ui.clone());
    svc.voice.hotkeys.set_escape_captured(true);
    let mut ctx = Ctx {
        in_batch: false,
        terminal_ok: system::foreground_accepts_commands(),
        cancel,
        access_mode: svc.store.get_settings().dn_ai_access_mode,
    };
    if ctx.cancelled() {
        return Err("Dihentikan.".to_string());
    }
    if !arg_str(args, "action").eq_ignore_ascii_case("batch") {
        return run_one(svc, &ctx, args).await;
    }

    let steps = args
        .get("actions")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "action=batch membutuhkan array 'actions'.".to_string())?;
    let mut done: Vec<String> = Vec::new();
    for (i, step) in steps.iter().filter_map(|s| s.as_object()).take(MAX_BATCH_STEPS).enumerate() {
        if ctx.cancelled() {
            return Err(batch_stopped(&done, i + 1, "Dihentikan."));
        }
        ctx.in_batch = i > 0;
        match run_one(svc, &ctx, step).await {
            Ok(msg) => done.push(format!("{}. {msg}", i + 1)),
            Err(e) => {
                svc.guide_overlay.hide_pointer();
                return Err(batch_stopped(&done, i + 1, &e));
            }
        }
    }
    if steps.len() > MAX_BATCH_STEPS {
        done.push(format!(
            "Baru {MAX_BATCH_STEPS} dari {} langkah yang dijalankan. Lanjutkan sisanya di panggilan berikutnya.",
            steps.len()
        ));
    }
    Ok(if done.is_empty() { "Batch kosong.".to_string() } else { done.join("\n") })
}

/// Lists what already ran, so the model resumes instead of starting over.
fn batch_stopped(done: &[String], at: usize, why: &str) -> String {
    let mut out = format!("Batch berhenti di langkah {at}: {why}");
    if !done.is_empty() {
        out.push_str("\nLangkah yang SUDAH dijalankan (jangan diulang):\n");
        out.push_str(&done.join("\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real mouse and keyboard, so a test may only act while its own window is in front.
    pub(super) fn only_in_a_test_window(args: &Map<String, Value>) -> Result<(), String> {
        let front = Desktop::now();
        let own_pid = TEST_APP_PID.load(Ordering::SeqCst);
        let in_front = front.get(front.front).is_some_and(|w| own_pid != 0 && w.pid == own_pid);
        let key = arg_str(args, "key").to_lowercase();
        if !in_front || key.contains("win") || key.contains("alt+tab") {
            return Err("Hanya jendela uji yang boleh dipakai.".to_string());
        }
        Ok(())
    }

    static TEST_APP_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn last(seen: bool, share: f32) -> LastClick {
        LastClick {
            kind: "click",
            target: "Bold".into(),
            at: (500, 80),
            when: Instant::now(),
            seen,
            share,
            after: None,
            control: None,
        }
    }

    fn quiet(share: f32) -> Change {
        Change { near: 0, far: 0, share, window_changed: false, area: None }
    }

    #[test]
    fn a_second_click_on_the_same_button_is_held_back() {
        assert!(is_repeat(&last(true, 0.001), "click", "", (504, 77), None, Some(&quiet(0.0))));
        assert!(is_repeat(&last(false, 0.0), "click", "", (500, 80), None, Some(&quiet(0.0))));
        // Another point of the same checkbox.
        let id = |n: i32, role: &str| PointInfo {
            role: role.into(),
            interactive: true,
            runtime_id: vec![42, n],
            ..Default::default()
        };
        let on = |c: PointInfo| LastClick { control: Some(c), target: String::new(), ..last(true, 0.001) };
        let far = |l: &LastClick, c: PointInfo| is_repeat(l, "click", "", (435, 80), Some(&c), Some(&quiet(0.0)));
        assert!(far(&on(id(1, "CheckBox")), id(1, "CheckBox")));
        assert!(!far(&on(id(1, "CheckBox")), id(2, "CheckBox")));
        assert!(!far(&on(id(1, "Slider")), id(1, "Slider")));
        // Same name, slightly different coordinates from the visual pointer.
        assert!(is_repeat(&last(true, 0.001), "click", "bold", (560, 95), None, Some(&quiet(0.0))));
    }

    #[test]
    fn real_new_clicks_are_not_held_back() {
        let l = last(true, 0.001);
        assert!(!is_repeat(&l, "click", "Italic", (540, 80), None, Some(&quiet(0.0))));
        assert!(!is_repeat(&l, "double_click", "", (500, 80), None, Some(&quiet(0.0))));
        // "Berikutnya" on a wizard: the first click replaced the page.
        assert!(!is_repeat(&last(true, 0.5), "click", "", (500, 80), None, Some(&quiet(0.0))));
        // The page finished loading after the first click.
        assert!(!is_repeat(&l, "click", "", (500, 80), None, Some(&quiet(0.4))));
        // The first click missed, so trying the same name elsewhere is a real retry.
        assert!(!is_repeat(&last(false, 0.0), "click", "Bold", (900, 300), None, Some(&quiet(0.0))));
        let mut old = last(true, 0.001);
        if let Some(t) = Instant::now().checked_sub(REPEAT_WINDOW + Duration::from_secs(1)) {
            old.when = t;
            assert!(!is_repeat(&old, "click", "", (500, 80), None, Some(&quiet(0.0))));
        }
    }

    #[test]
    fn no_report_tells_the_model_to_click_again() {
        let m = repeat_message(&last(true, 0.0));
        assert!(m.contains("repeat=true") && m.contains("Tidak diklik lagi"));
        assert!(!CHANGED.contains("belum") && !NO_CHANGE.contains(CHANGED));
    }

    #[test]
    fn change_is_described_by_where_it_happened() {
        let c = |near, far, share, w| Change { near, far, share, window_changed: w, area: None };
        assert!(change_text(&c(20, 0, 0.0001, false)).contains("sekitar target"));
        assert!(change_text(&c(0, 50, 0.0003, false)).contains("bagian lain"));
        assert!(!c(0, 50, 0.0003, false).certain() && c(20, 0, 0.0001, false).certain());
        assert!(change_text(&c(500, 90_000, 0.6, false)).contains("tampilan berganti"));
        assert!(change_text(&c(0, 0, 0.0, true)).contains("jendela lain"));
        assert!(change_text(&c(20, 0, 0.0, false)).starts_with(CHANGED));
    }

    #[test]
    fn a_playing_video_is_not_waited_for_but_a_progress_bar_is() {
        let window = Some((0, 0, 1920, 1200));
        let step = |area| Change { near: 0, far: 900, share: 0.05, window_changed: false, area: Some(area) };
        let run = |areas: &dyn Fn(i32) -> Area| {
            let mut p = Playing::default();
            (0..12).position(|i| p.goes_on(&step(areas(i)), window))
        };
        assert_eq!(run(&|_| (100, 100, 1200, 680)), Some(7), "video");
        assert_eq!(run(&|i| (100, 1100, 200 + i * 20, 12)), None, "bilah progres");
        // A page that is still building changes in a different place each time.
        assert_eq!(run(&|i| (0, i * 90, 1900, 80)), None, "halaman memuat");
        let mut p = Playing::default();
        for _ in 0..6 {
            assert!(!p.goes_on(&step((100, 100, 1200, 680)), window));
        }
        assert!(!p.goes_on(&quiet(0.0), window));
        assert!(!p.goes_on(&step((100, 100, 1200, 680)), window), "sempat diam, hitung dari awal");
    }

    #[test]
    fn a_scroll_step_never_skips_part_of_a_page() {
        for (height, dpi) in [(1150, 120), (1080, 96), (640, 96), (2100, 192)] {
            let px = notches_per_screen(height, dpi) as f32 * 100.0 * dpi as f32 / 96.0;
            assert!(px < height as f32, "{height} px pada {dpi} dpi: {px}");
        }
    }

    #[test]
    fn dragging_the_same_clip_again_is_held_back() {
        let last = LastDrag { from: (190, 218), when: Instant::now() };
        assert!(same_drag(Some(&last), (194, 214)).is_some());
        assert!(same_drag(Some(&last), (290, 218)).is_none(), "klip lain");
        assert!(same_drag(None, (190, 218)).is_none());
        assert!(drag_repeat_message(9).contains("repeat=true"));
    }

    #[test]
    fn long_or_structured_text_is_pasted() {
        assert!(!should_paste("Halo dunia", false));
        assert!(should_paste("baris 1\nbaris 2", false));
        assert!(should_paste(&"a".repeat(81), false));
        assert!(!should_paste("fn main() {}", false));
        assert!(should_paste("fn main() {}", true));
    }

    #[test]
    fn closeup_stays_on_the_screen() {
        let view = (0, 0, 1920, 1200);
        let (x, y, w, h) = closeup_area(view, (5, 5), 0.34);
        assert_eq!((x, y), (0, 0));
        assert!(w == 652 && h == 408);
        let (x, y, w, h) = closeup_area(view, (1919, 1199), 0.18);
        assert_eq!((x + w, y + h), (1920, 1200));
        let second = closeup_area((-1920, 0, 1920, 1080), (-10, 500), 0.2);
        assert!(second.0 < 0 && second.0 + second.2 <= 0);
    }

    #[test]
    fn arguments_accept_what_models_really_send() {
        let a = serde_json::json!({"norm_x": "512", "norm_y": 300.4, "submit": "true", "clear": false});
        let a = a.as_object().unwrap();
        assert_eq!(arg_i32(a, "norm_x"), Some(512));
        assert_eq!(arg_i32(a, "norm_y"), Some(300));
        assert!(arg_bool(a, &["submit"]));
        assert!(!arg_bool(a, &["clear", "replace_all"]));
    }

    #[test]
    fn a_stopped_batch_says_what_already_ran() {
        let s = batch_stopped(&["1. Klik A".into(), "2. Klik B".into()], 3, "Target hilang");
        assert!(s.starts_with("Batch berhenti di langkah 3: Target hilang"));
        assert!(s.contains("1. Klik A") && s.contains("jangan diulang"));
        assert!(!batch_stopped(&[], 1, "x").contains("SUDAH"));
    }

    /// A small app with real controls that logs every event it receives.
    const TEST_APP: &str = r#"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
$s = @{ bold=0; blank=0; plus=0; enter=0; moves=0; down=''; up=''; shiftclicks=0 }
$f = New-Object Windows.Forms.Form
$f.Text = 'SelaBar Uji Klik'; $f.TopMost = $true; $f.StartPosition = 'CenterScreen'
$f.ClientSize = New-Object Drawing.Size(860, 520)
function Add($c, $x, $y, $w, $h) { $c.SetBounds($x, $y, $w, $h); $f.Controls.Add($c); $c }
$bold = Add (New-Object Windows.Forms.CheckBox) 30 20 120 30; $bold.Text = 'Bold'; $bold.Add_Click({ $s.bold++ })
$plus = Add (New-Object Windows.Forms.Button) 200 20 60 30; $plus.Text = 'Tambah'; $plus.Add_Click({ $s.plus++; $num.Text = "$($s.plus)" })
$num = Add (New-Object Windows.Forms.Label) 280 25 80 24; $num.Text = '0'
$off = Add (New-Object Windows.Forms.Button) 400 20 90 30; $off.Text = 'Kirim'; $off.Enabled = $false
$lab = Add (New-Object Windows.Forms.Label) 30 75 60 22; $lab.Text = 'Nama'
$name = Add (New-Object Windows.Forms.TextBox) 100 72 260 26; $name.AccessibleName = 'Nama'
$name.Add_KeyDown({ if ($_.KeyCode -eq 'Return') { $s.enter++; $_.SuppressKeyPress = $true } })
$list = Add (New-Object Windows.Forms.ListBox) 30 120 200 150; $list.SelectionMode = 'MultiExtended'
1..60 | ForEach-Object { [void]$list.Items.Add("Baris $_") }
$pad = Add (New-Object Windows.Forms.Panel) 260 120 560 150; $pad.BackColor = 'Gainsboro'
$knob = New-Object Windows.Forms.Panel; $knob.SetBounds(20, 55, 40, 40); $knob.BackColor = 'SteelBlue'; $pad.Controls.Add($knob)
$knob.Add_MouseDown({ $s.down = 'ya' })
$knob.Add_MouseMove({ if ($_.Button -eq 'Left') { $s.moves++; $knob.Left += $_.X - 20 } })
$knob.Add_MouseUp({ $s.up = 'ya' })
$blank = Add (New-Object Windows.Forms.Panel) 260 300 560 180; $blank.Add_MouseClick({ $s.blank++ })
$t = New-Object Windows.Forms.Timer; $t.Interval = 40
$t.Add_Tick({
  $r = @{}
  foreach ($p in @{ bold=$bold; plus=$plus; off=$off; name=$name; list=$list; knob=$knob; pad=$pad; blank=$blank }.GetEnumerator()) {
    $q = $p.Value.PointToScreen((New-Object Drawing.Point(0, 0))); $r[$p.Key] = @($q.X, $q.Y, $p.Value.Width, $p.Value.Height)
  }
  $o = $s.Clone(); $o.rects = $r; $o.checked = $bold.Checked; $o.text = $name.Text
  $o.selected = $list.SelectedIndices.Count; $o.top = $list.TopIndex; $o.knob = $knob.Left; $o.scale = $f.DeviceDpi
  [IO.File]::WriteAllText($env:SELABAR_UJI + '.tmp', ($o | ConvertTo-Json -Compress -Depth 5)); Move-Item -Force ($env:SELABAR_UJI + '.tmp') $env:SELABAR_UJI
})
$f.Add_Shown({ $f.Activate(); $t.Start() })
$stop = New-Object Windows.Forms.Timer; $stop.Interval = 240000; $stop.Add_Tick({ $f.Close() }); $stop.Start()
[void]$f.ShowDialog()
"#;

    fn user_idle_secs() -> u64 {
        use windows::Win32::System::SystemInformation::GetTickCount;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut l = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        unsafe {
            let _ = GetLastInputInfo(&mut l);
            (GetTickCount().wrapping_sub(l.dwTime) / 1000) as u64
        }
    }

    /// The test app, started in front. Dropping it closes the app and gives the mouse back.
    struct App {
        child: std::process::Child,
        dir: std::path::PathBuf,
        cursor: (i32, i32),
        front: isize,
    }

    /// Looks like an editor that draws its own interface: UI Automation sees one empty pane. Tools
    /// open a second window with the same title, as CapCut does.
    const STUDIO_APP: &str = r#"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$s = @{ deleted=''; tools=0; toolsopen=$false; created=0; menus=0; clicks=0; play=0; skipped=0; scrolls=0; removed=0 }
$font = New-Object Drawing.Font('Segoe UI', 11)
$big = New-Object Drawing.Font('Segoe UI Semibold', 15)
function Save { [IO.File]::WriteAllText($env:SELABAR_UJI, ($s | ConvertTo-Json -Compress)) }
function Flicker($c) { $c.GetType().GetProperty('DoubleBuffered', [Reflection.BindingFlags]'NonPublic,Instance').SetValue($c, $true, $null) }
$projects = New-Object Collections.ArrayList; [void]$projects.AddRange(@('1229', '1109', 'tugas pbo', '0930', '0821'))
$script:page = 'home'; $script:top = 0; $script:tick = 0; $script:picked = ''
$f = New-Object Windows.Forms.Form
$f.Text = 'Uji Studio'; $f.TopMost = $true; $f.StartPosition = 'CenterScreen'
$f.ClientSize = New-Object Drawing.Size(1050, 640); $f.BackColor = [Drawing.Color]::FromArgb(16,16,18); Flicker $f
$report = @('Traffic untuk SelaBar', 'Git clones 14 hari terakhir', 'Total clones 418', 'Unique cloners 126', '', '', '', '', '', '', '', '', '',
  'Visitors 14 hari terakhir', 'Total views 2371', 'Unique visitors 689', '', '', '', '', '', '', '', '', 'Situs perujuk', 'github.com 512', 'reddit.com 97', 'google.com 61', '', '', '', '', 'Akhir halaman laporan')
$f.Add_Paint({ param($o, $e)
  $g = $e.Graphics; $g.TextRenderingHint = 'ClearTypeGridFit'
  $w = [Drawing.Brushes]::Gainsboro
  if ($script:page -eq 'home') {
    $g.FillRectangle([Drawing.Brushes]::Teal, 200, 20, 800, 110); $g.DrawString('Create project', $big, $w, 520, 60)
    $g.DrawString('Home', $font, $w, 40, 40); $g.DrawString('Templates', $font, $w, 40, 90)
    $x = 210; foreach ($t in 'AI video','AI image','Video translator','Text to speech','Auto cutout') { $g.DrawString($t, $font, $w, $x, 220); $x += 160 }
    $g.DrawString('Projects', $big, $w, 200, 300); $g.DrawString('Trash', $font, $w, 930, 305)
    $x = 210; foreach ($p in $projects) { $g.FillRectangle([Drawing.Brushes]::DimGray, $x, 350, 120, 110); $g.DrawString($p, $font, $w, $x, 468); $x += 160 }
  } elseif ($script:page -eq 'video') {
    $g.DrawString('Mix saya - daftar putar', $big, $w, 30, 520)
    $c = [Drawing.Color]::FromArgb(($script:tick * 23) % 255, ($script:tick * 41) % 255, 120)
    $b = New-Object Drawing.SolidBrush $c; $g.FillRectangle($b, 30, 20, 780, 470); $b.Dispose()
    if ($s.skipped -eq 0) { $g.FillRectangle([Drawing.Brushes]::Black, 660, 420, 130, 44); $g.DrawString('Skip ad', $font, $w, 690, 430) }
  } elseif ($script:page -eq 'report') {
    $y = 20 - $script:top; foreach ($l in $report) { $g.DrawString($l, $big, $w, 60, $y); $y += 60 }
  }
})
$menu = New-Object Windows.Forms.Form
$menu.FormBorderStyle = 'None'; $menu.ShowInTaskbar = $false; $menu.TopMost = $true; $menu.StartPosition = 'Manual'
$menu.Size = New-Object Drawing.Size(180, 130); $menu.BackColor = [Drawing.Color]::FromArgb(45,45,50)
$menu.Add_Paint({ param($o, $e) $y = 10; foreach ($t in 'Rename','Duplicate','Delete') { $e.Graphics.DrawString($t, $font, [Drawing.Brushes]::White, 16, $y); $y += 40 } })
$menu.Add_MouseClick({ param($o, $e)
  $menu.Hide()
  if ($e.Y -gt 88 -and $script:picked) { $projects.Remove($script:picked); $s.deleted = $script:picked; $s.removed++; $f.Invalidate() }
  Save
})
$menu.Add_Deactivate({ $menu.Hide() })
function OpenTools {
  $t = New-Object Windows.Forms.Form
  $t.Text = 'Uji Studio'; $t.TopMost = $true; $t.StartPosition = 'CenterScreen'; $t.ClientSize = New-Object Drawing.Size(1040, 630)
  $t.BackColor = [Drawing.Color]::FromArgb(10,10,12)
  $t.Add_Paint({ param($o, $e) $g = $e.Graphics
    $g.DrawString('Text to speech', $big, [Drawing.Brushes]::White, 40, 30); $g.DrawString('Voice changer', $big, [Drawing.Brushes]::Gray, 260, 30)
    $g.DrawString('Select a voice', $big, [Drawing.Brushes]::White, 700, 30); $y = 90
    foreach ($v in 'Amelia','Malcolm','Matthew','Yukiko','Detective') { $g.DrawString($v, $font, [Drawing.Brushes]::White, 720, $y); $y += 60 } })
  $t.Add_FormClosed({ $s.toolsopen = $false; Save }); $s.tools++; $s.toolsopen = $true; $t.Show($null); $t.Activate(); Save
}
$f.Add_MouseDown({ param($o, $e)
  $s.clicks++
  if ($script:page -eq 'home') {
    $i = [Math]::Floor(($e.X - 210) / 160)
    if ($e.Y -ge 350 -and $e.Y -le 495 -and $i -ge 0 -and $i -lt $projects.Count) {
      if ($e.Button -eq 'Right') { $script:picked = $projects[$i]; $s.menus++; $menu.Location = $f.PointToScreen($e.Location); $menu.Show(); $menu.Activate() }
    } elseif ($e.Y -ge 200 -and $e.Y -le 260 -and $e.X -ge 680 -and $e.X -le 820) { OpenTools }
    elseif ($e.Y -le 130 -and $e.X -ge 200) { $s.created++ }
  } elseif ($script:page -eq 'video') {
    if ($e.X -ge 660 -and $e.X -le 790 -and $e.Y -ge 420 -and $e.Y -le 464) { $s.skipped++ } else { $s.play++ }
  }
  Save
})
$f.Add_MouseWheel({ param($o, $e) $s.scrolls++; $script:top = [Math]::Max(0, [Math]::Min(1360, $script:top - $e.Delta)); $f.Invalidate(); Save })
$anim = New-Object Windows.Forms.Timer; $anim.Interval = 60
$anim.Add_Tick({
  $want = "$env:SELABAR_UJI.page"
  if (Test-Path $want) { $script:page = (Get-Content $want -Raw).Trim(); Remove-Item $want; $script:top = 0; $f.Invalidate() }
  if ($script:page -eq 'video') { $script:tick++; $f.Invalidate((New-Object Drawing.Rectangle(30, 20, 780, 470))) }
}); $anim.Start()
$stop = New-Object Windows.Forms.Timer; $stop.Interval = 240000; $stop.Add_Tick({ $f.Close() }); $stop.Start()
$f.Add_Shown({ $f.Activate(); Save })
[Windows.Forms.Application]::Run($f)
"#;

    impl App {
        fn start() -> Self {
            Self::open(TEST_APP, "SelaBar Uji Klik")
        }

        /// Shows another page of the studio.
        fn page(&self, name: &str) {
            std::fs::write(self.dir.join("state.json.page"), name).unwrap();
            std::thread::sleep(Duration::from_millis(400));
        }

        fn open(script_text: &str, title: &str) -> Self {
            use std::os::windows::process::CommandExt;
            use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetPhysicalCursorPos};
            assert!(user_idle_secs() >= 20, "komputer sedang dipakai, coba lagi nanti");
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "selabar-uji-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let script = dir.join("app.ps1");
            std::fs::write(&script, format!("\u{feff}{script_text}")).unwrap();
            let (cursor, front) = unsafe {
                let mut p = windows::Win32::Foundation::POINT::default();
                let _ = GetPhysicalCursorPos(&mut p);
                ((p.x, p.y), GetForegroundWindow().0 as isize)
            };
            let child = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&script)
                .env("SELABAR_UJI", dir.join("state.json"))
                .creation_flags(0x0800_0000)
                .spawn()
                .unwrap();
            TEST_APP_PID.store(child.id(), Ordering::SeqCst);
            let app = Self { child, dir, cursor, front };
            let deadline = Instant::now() + Duration::from_secs(20);
            while app.state().is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            std::thread::sleep(Duration::from_millis(500));
            assert!(app.state().is_some(), "aplikasi uji tidak jalan");
            assert_eq!(system::foreground_app().1, title);
            app
        }

        fn state(&self) -> Option<Value> {
            // The app may be writing at this very moment.
            (0..20).find_map(|i| {
                std::thread::sleep(Duration::from_millis(if i == 0 { 0 } else { 15 }));
                serde_json::from_str(&std::fs::read_to_string(self.dir.join("state.json")).ok()?).ok()
            })
        }

        fn num(&self, key: &str) -> i64 {
            self.state().and_then(|s| s[key].as_i64()).unwrap_or(-1)
        }

        fn text(&self) -> String {
            self.state().and_then(|s| s["text"].as_str().map(str::to_string)).unwrap_or_default()
        }
    }

    impl Drop for App {
        fn drop(&mut self) {
            TEST_APP_PID.store(0, Ordering::SeqCst);
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
            input::move_to(self.cursor.0, self.cursor.1);
            let _ = win::focus_hwnd(self.front);
        }
    }

    /// Everything that went wrong in a real editor, in a window that behaves like one.
    /// `cargo test --lib -- --ignored live_studio --nocapture`
    #[test]
    #[ignore]
    fn live_studio_is_operated_by_its_words_and_wrong_turns_are_left() {
        let app = App::open(STUDIO_APP, "Uji Studio");
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let (svc, _asked) = crate::backend::test_services(&app.dir.join("store"), rt.handle().clone());
        let mut settings = serde_json::to_value(svc.store.get_settings()).unwrap();
        settings["dexterEnabled"] = Value::Bool(false);
        svc.store.set(None, "settings", settings);
        svc.screen_ring.set_private_mode(true);
        forget_task();
        let act = |v: Value| {
            let t = Instant::now();
            let r = rt.block_on(run(&svc, v.as_object().unwrap(), None));
            println!("{:>5} ms  {v}\n          {r:?}", t.elapsed().as_millis());
            r
        };

        let menu = act(serde_json::json!({"action": "right_click", "target": "tugas pbo"})).unwrap();
        assert!(app.num("menus") == 1 && menu.contains("Delete"), "{menu}");
        let gone = act(serde_json::json!({"action": "click", "target": "Delete"})).unwrap();
        assert_eq!(app.state().unwrap()["deleted"].as_str(), Some("tugas pbo"));
        assert!(gone.contains("eks yang hilang") && gone.contains("tugas pbo"), "{gone}");
        // Now it is gone, asking for it must not click anywhere.
        let clicks = app.num("clicks");
        let missing = act(serde_json::json!({"action": "right_click", "target": "tugas pbo"})).unwrap_err();
        assert!(missing.contains("tidak ditemukan") && app.num("clicks") == clicks, "{missing}");

        let wrong = act(serde_json::json!({"action": "click", "target": "Text to speech"})).unwrap();
        assert!(wrong.contains("Jendela BARU") && !wrong.contains("Klik berhasil, lanjut"), "{wrong}");
        assert_eq!(app.state().unwrap()["toolsopen"].as_bool(), Some(true));
        let back = act(serde_json::json!({"action": "back"})).unwrap();
        assert!(back.contains("ditutup"), "{back}");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(app.state().unwrap()["toolsopen"].as_bool(), Some(false));
        assert_eq!(system::foreground_app().1, "Uji Studio");

        app.page("video");
        let t = Instant::now();
        let waited = act(serde_json::json!({"action": "wait", "until": "stable"})).unwrap();
        assert!(waited.contains("Jangan menunggu lagi") && t.elapsed() < Duration::from_secs(4), "{waited}");
        act(serde_json::json!({"action": "click", "target": "Skip ad"})).unwrap();
        assert_eq!(app.num("skipped"), 1);

        app.page("report");
        forget_task();
        let down = |n: i32| serde_json::json!({"action": "scroll", "dir": "down", "amount": n});
        // One long scroll reads everything it passes, including the part that was visible before.
        let first = act(down(20)).unwrap();
        for part in ["418", "126", "2371", "689", "512"] {
            assert!(first.contains(part), "{part} terlewat: {first}");
        }
        let up = serde_json::json!({"action": "scroll", "dir": "up", "amount": 30});
        act(up.clone()).unwrap();
        act(down(30)).unwrap();
        let scrolls = app.num("scrolls");
        let refused = act(up).unwrap();
        assert!(refused.contains("Tidak digulir lagi") && app.num("scrolls") == scrolls, "{refused}");
    }

    /// Mouse events as a person would cause them.
    fn user_moves(from: (i32, i32), steps: i32) {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        for i in 0..steps {
            let _ = from;
            let ev = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: if i % 8 < 4 { 9 } else { -9 },
                        dy: 2,
                        dwFlags: MOUSEEVENTF_MOVE,
                        dwExtraInfo: crate::backend::user_input::TEST_USER_TAG,
                        ..Default::default()
                    },
                },
            };
            unsafe { SendInput(&[ev], std::mem::size_of::<INPUT>() as i32) };
            std::thread::sleep(Duration::from_millis(12));
        }
    }

    /// `cargo test --lib -- --ignored live_takeover --nocapture`
    #[test]
    #[ignore]
    fn live_takeover_pauses_the_agent_and_gives_the_mouse_back() {
        let app = App::start();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let (svc, _asked) = crate::backend::test_services(&app.dir.join("store"), rt.handle().clone());
        forget_task();
        let click = serde_json::json!({"action": "click", "target": "Bold"});
        let click = click.as_object().unwrap();

        // Without anybody touching the mouse the agent's own moves never pause it.
        let hands = takeover::watch(&svc);
        let t = Instant::now();
        rt.block_on(run(&svc, click, None)).unwrap();
        let undisturbed = t.elapsed();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!takeover::paused() && app.num("bold") == 1);

        // The user moves the mouse while the model is thinking.
        user_moves(input::cursor_pos(), 30);
        std::thread::sleep(Duration::from_millis(150));
        assert!(takeover::paused(), "gerakan mouse tidak menjeda");
        let t = Instant::now();
        let mut again = click.clone();
        again.insert("repeat".into(), Value::Bool(true));
        rt.block_on(run(&svc, &again, None)).unwrap();
        println!("tanpa gangguan {undisturbed:?}, dengan jeda {:?}", t.elapsed());
        assert!(t.elapsed() > Duration::from_millis(2_000) && app.num("bold") == 2);

        // "Batal" on the pill ends the task without another click.
        user_moves(input::cursor_pos(), 30);
        std::thread::sleep(Duration::from_millis(150));
        svc.guide_overlay.resolve_pending_confirm(false);
        let stopped = rt.block_on(run(&svc, &again, None)).unwrap_err();
        assert!(stopped.contains("berhenti") && app.num("bold") == 2, "{stopped}");
        drop(hands);
    }

    /// Services with the provider of the real app, for tests of the whole agent.
    fn real_agent(app: &App, rt: &tokio::runtime::Runtime) -> BackendServices {
        let real = std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("SelaBar").join("store.json");
        let all: Value = serde_json::from_str(&std::fs::read_to_string(real).unwrap()).unwrap();
        let (svc, _asked) = crate::backend::test_services(&app.dir.join("store"), rt.handle().clone());
        let mut settings = all["settings"].clone();
        settings["diveMode"] = Value::Bool(false);
        settings["dexterEnabled"] = Value::Bool(false);
        svc.store.set(None, "settings", settings);
        assert!(!svc.store.get_settings().dive_mode && !svc.store.get_settings().dexter_enabled);
        svc.screen_ring.set_private_mode(true);
        // Live voice sends a screenshot along with the command.
        svc.voice.hotkeys.set_live(true);
        svc
    }

    fn ask(svc: &BackendServices, rt: &tokio::runtime::Runtime, title: &str, prompt: &str) -> String {
        assert_eq!(system::foreground_app().1, title, "jendela lain di depan");
        let t = Instant::now();
        let out = rt.block_on(crate::logic::executor::run_agent_loop(
            svc, prompt, &[], true, crate::logic::router::RouterSurface::Voice, None, None, None,
        ));
        std::thread::sleep(Duration::from_millis(150));
        println!("{:>5.1} dtk  {prompt}\n   langkah: {}\n   jawab: {}", t.elapsed().as_secs_f32(), out.cmd, out.text);
        out.text
    }

    /// The tasks that went in circles in the real app, with the model of the real app.
    /// `cargo test --lib -- --ignored live_model_studio --nocapture`
    #[test]
    #[ignore]
    fn live_model_studio_tasks_end_when_they_are_done() {
        let app = App::open(STUDIO_APP, "Uji Studio");
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let svc = real_agent(&app, &rt);
        ask(&svc, &rt, "Uji Studio", "hapus project tugas pbo");
        let s = app.state().unwrap();
        println!("   {s}");
        assert!(s["deleted"] == "tugas pbo" && s["removed"] == 1 && s["created"] == 0 && s["toolsopen"] == false);

        app.page("video");
        ask(&svc, &rt, "Uji Studio", "skip iklannya");
        assert_eq!(app.num("skipped"), 1);

        app.page("report");
        let told = ask(&svc, &rt, "Uji Studio", "jelasin traffic repo ini, berapa clones sama visitors-nya");
        println!("   scroll={}", app.num("scrolls"));
        let digits: String = told.chars().filter(|c| c.is_ascii_digit()).collect();
        assert!(digits.contains("418") && digits.contains("2371"), "{told}");
        assert!(app.num("scrolls") <= 40);
    }

    /// The whole agent with the provider from the real app: does the model stop after one click?
    /// Private mode blacks out everything except the test window in the screenshots it sends.
    /// `cargo test --lib -- --ignored live_agent --nocapture`
    #[test]
    #[ignore]
    fn live_agent_finishes_simple_and_editing_tasks_without_extra_clicks() {
        let app = App::start();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let svc = real_agent(&app, &rt);
        let ask = |prompt: &str| ask(&svc, &rt, "SelaBar Uji Klik", prompt);
        ask("centang Bold");
        println!("   bold={} aktif={}", app.num("bold"), app.state().unwrap()["checked"]);
        ask("tekan tombol Tambah 3 kali, lalu isi kolom Nama dengan Budi Santoso");
        println!("   plus={} nama={:?}", app.num("plus"), app.text());
        ask("geser kotak biru sampai ujung kanan area abu-abu");
        println!("   knob={} gerakan={}", app.num("knob"), app.num("moves"));

        assert_eq!((app.num("bold"), app.state().unwrap()["checked"].as_bool()), (1, Some(true)));
        assert_eq!((app.num("plus"), app.text().as_str()), (3, "Budi Santoso"));
        assert!(app.num("knob") > 300);
    }

    /// Where the model points for things without text, with and without the list of screen text.
    /// Only the picture of the test window is sent. `-- --ignored live_pointing --nocapture`
    #[test]
    #[ignore]
    fn live_pointing_with_and_without_the_text_list() {
        use crate::logic::router;
        let app = App::start();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let svc = real_agent(&app, &rt);
        rt.block_on(screen_reader::read(&svc)).unwrap();
        let shot = crate::logic::executor::capture_screen_observation_msg(&svc, "Screenshot layar saat ini.").unwrap();
        let listing = shot["content"][0]["text"].as_str().unwrap().to_string();
        println!("{listing}");
        let sys = router::build_agent_system_prompt(&svc.store, router::RouterSurface::Voice);
        for (with_list, low) in [(true, true)] {
            router::set_low_effort(&svc.store, low);
            let mut shot = shot.clone();
            if !with_list {
                shot["content"][0]["text"] = listing.split(crate::logic::executor::SCREEN_TEXT_MARK).next().unwrap().into();
            }
            let mut runs = tokio::task::JoinSet::new();
            for ask in ["Klik kotak biru dengan norm_x/norm_y.", "Klik kolom isian di samping tulisan Nama dengan norm_x/norm_y."] {
                for _ in 0..12 {
                    let mut user = shot.clone();
                    user["content"].as_array_mut().unwrap().insert(0, serde_json::json!({"type": "text", "text": ask}));
                    let msgs = vec![serde_json::json!({"role": "system", "content": sys}), user];
                    let store = svc.store.clone();
                    runs.spawn_on(
                        async move {
                            let r = router::agent_step(&store, None, router::RouterSurface::Voice, &msgs, true).await;
                            let a = r.tool_calls.first().map(|c| Value::Object(c.args.clone())).unwrap_or(Value::Null);
                            println!("daftar={with_list} ringan={low} {:.12} -> {a}", &ask[5..]);
                        },
                        rt.handle(),
                    );
                }
            }
            rt.block_on(async { while runs.join_next().await.is_some() {} });
        }
        println!("benar: kotak biru 416,456; kolom Nama 370,338");
    }

    /// Clicks, types and drags in a window of its own with the real mouse, so it only runs by hand
    /// and only while nobody uses the computer:
    /// `cargo test --lib -- --ignored live_clicks --nocapture`
    #[test]
    #[ignore]
    fn live_clicks_land_once_and_are_reported_truthfully() {
        let app = App::start();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let (svc, _asked) = crate::backend::test_services(&app.dir.join("store"), rt.handle().clone());
        let _px = crate::backend::screen_ring::PhysicalPixels::enter();
        // The app is not DPI aware, so take the scale from its real window size.
        let area = unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetClientRect};
            use windows::Win32::Graphics::Gdi::ClientToScreen;
            let h = FindWindowW(None, windows_core::w!("SelaBar Uji Klik")).unwrap();
            let mut r = windows::Win32::Foundation::RECT::default();
            GetClientRect(h, &mut r).unwrap();
            let mut o = windows::Win32::Foundation::POINT::default();
            let _ = ClientToScreen(h, &mut o);
            (o.x, o.y, r.right as f64 / 860.0, r.bottom as f64 / 520.0)
        };
        println!("skala jendela {:.2}x{:.2}", area.2, area.3);
        let at = |x: i32, y: i32| {
            (area.0 + (x as f64 * area.2) as i32, area.1 + (y as f64 * area.3) as i32)
        };
        let act = |v: Value| -> Result<String, String> {
            let t = Instant::now();
            let r = rt.block_on(run(&svc, v.as_object().unwrap(), None));
            std::thread::sleep(Duration::from_millis(120));
            println!("{:>5} ms  {v}\n          {r:?}", t.elapsed().as_millis());
            r
        };
        let num = |k: &str| app.num(k);

        // One click, reported with the button's own state.
        let m = act(serde_json::json!({"action": "click", "target": "Bold"})).unwrap();
        assert!(m.contains(CHANGED) && m.contains("Bold") && m.contains("Status sekarang: aktif"), "{m}");
        assert_eq!(num("bold"), 1);
        // The "let me verify" click does not go through.
        let m = act(serde_json::json!({"action": "click", "target": "Bold"})).unwrap();
        assert!(m.starts_with("Tidak diklik lagi"), "{m}");
        let (bx, by) = at(38, 35);
        act(serde_json::json!({"action": "click", "x": bx, "y": by})).unwrap();
        assert_eq!(num("bold"), 1);
        let m = act(serde_json::json!({"action": "click", "target": "Bold", "repeat": true})).unwrap();
        assert!(m.contains("nonaktif"), "{m}");
        assert_eq!(num("bold"), 2);

        // Nothing visible happens: said plainly, and still only one click.
        let (x, y) = at(600, 400);
        let m = act(serde_json::json!({"action": "click", "x": x, "y": y})).unwrap();
        assert!(m.contains(NO_CHANGE) && m.contains("jangan diulang"), "{m}");
        assert_eq!(num("blank"), 1);
        let m = act(serde_json::json!({"action": "click", "target": "Tambah", "count": 5})).unwrap();
        assert!(m.contains("5x"), "{m}");
        assert_eq!(num("plus"), 5);
        let (x, y) = at(445, 35);
        let m = act(serde_json::json!({"action": "click", "x": x, "y": y})).unwrap();
        assert!(m.contains("sedang nonaktif"), "{m}");

        // Typing is read back from the field, and Enter goes once.
        let m = act(serde_json::json!({"action": "type", "target": "Nama", "text": "Halo dunia", "clear": true, "submit": true})).unwrap();
        assert!(m.contains("teks terbaca di kolomnya"), "{m}");
        assert_eq!((app.text().as_str(), num("enter")), ("Halo dunia", 1));
        act(serde_json::json!({"action": "key", "key": "ctrl+shift+left"})).unwrap();
        act(serde_json::json!({"action": "key", "key": "delete"})).unwrap();
        assert_eq!(app.text(), "Halo ");
        act(serde_json::json!({"action": "key", "key": "shift+home backspace"})).unwrap();
        assert_eq!(app.text(), "");

        // Ctrl+click adds to a selection; the wheel moves the list under the cursor.
        let (lx, ly) = at(90, 128);
        act(serde_json::json!({"action": "click", "x": lx, "y": ly})).unwrap();
        let (lx, ly2) = at(90, 175);
        act(serde_json::json!({"action": "click", "x": lx, "y": ly2, "modifiers": "ctrl"})).unwrap();
        assert_eq!(num("selected"), 2);
        let m = act(serde_json::json!({"action": "scroll", "x": lx, "y": ly, "dir": "down", "amount": 5})).unwrap();
        assert!(num("top") > 0 && m.contains(CHANGED), "{m}");

        // A drag passes through the space in between.
        let (from, to) = (at(300, 195), at(700, 195));
        let m = act(serde_json::json!({"action": "drag", "x": from.0, "y": from.1, "to_x": to.0, "to_y": to.1})).unwrap();
        assert!(m.contains(CHANGED), "{m}");
        assert!(num("moves") >= 10, "hanya {} gerakan", num("moves"));
        assert!((num("knob") - 420).abs() <= 6, "berhenti di {}", num("knob"));

        // Looking closer changes nothing in the app.
        let before = app.state().unwrap();
        act(serde_json::json!({"action": "look", "x": from.0, "y": from.1, "size": "small"})).unwrap();
        assert!(svc.screen_ring.take_pending_closeup().is_some_and(|c| !c.jpeg_bytes.is_empty()));
        assert_eq!(app.state().unwrap(), before);

        // Three steps in one call.
        let m = act(serde_json::json!({"action": "batch", "actions": [
            {"action": "click", "target": "Nama"},
            {"action": "type", "text": "satu"},
            {"action": "key", "key": "home"},
            {"action": "type", "text": "dua "}
        ]})).unwrap();
        assert_eq!(app.text(), "dua satu", "{m}");
    }
}

//! Synthetic keyboard and mouse input for the desktop agent.
//!
//! Every event carries `SELABAR_SYNTHETIC_INPUT_TAG` so our own hooks can ignore it.

use crate::backend::screen_ring::PhysicalPixels;
use crate::backend::ui_auto::SELABAR_SYNTHETIC_INPUT_TAG;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, VkKeyScanW, INPUT, INPUT_0, INPUT_KEYBOARD,
    INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    MAPVK_VK_TO_VSC, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SetCursorPos, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

const VK_CTRL: u16 = 0x11;
const VK_SHIFT: u16 = 0x10;
const VK_ALT: u16 = 0x12;
const VK_WIN: u16 = 0x5B;

/// Longest key sequence one call may send, e.g. `"ctrl+k ctrl+s"`.
const MAX_CHORDS: usize = 12;
const MAX_REPEAT: u32 = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    pub mods: Vec<u16>,
    pub key: u16,
}

fn modifier_vk(name: &str) -> Option<u16> {
    Some(match name {
        "ctrl" | "control" | "ctl" | "cmd" | "command" => VK_CTRL,
        "shift" => VK_SHIFT,
        "alt" | "option" | "opt" => VK_ALT,
        "win" | "windows" | "super" | "meta" => VK_WIN,
        _ => return None,
    })
}

fn modifier_name(vk: u16) -> &'static str {
    match vk {
        VK_CTRL => "ctrl",
        VK_SHIFT => "shift",
        VK_ALT => "alt",
        _ => "win",
    }
}

const NAMED_KEYS: &[(&str, u16)] = &[
    ("enter", 0x0D),
    ("return", 0x0D),
    ("tab", 0x09),
    ("esc", 0x1B),
    ("escape", 0x1B),
    ("space", 0x20),
    ("spacebar", 0x20),
    ("backspace", 0x08),
    ("delete", 0x2E),
    ("del", 0x2E),
    ("insert", 0x2D),
    ("ins", 0x2D),
    ("up", 0x26),
    ("arrowup", 0x26),
    ("down", 0x28),
    ("arrowdown", 0x28),
    ("left", 0x25),
    ("arrowleft", 0x25),
    ("right", 0x27),
    ("arrowright", 0x27),
    ("home", 0x24),
    ("end", 0x23),
    ("pageup", 0x21),
    ("page_up", 0x21),
    ("pgup", 0x21),
    ("pagedown", 0x22),
    ("page_down", 0x22),
    ("pgdn", 0x22),
    ("printscreen", 0x2C),
    ("pause", 0x13),
    ("menu", 0x5D),
    ("contextmenu", 0x5D),
    ("numadd", 0x6B),
    ("numsubtract", 0x6D),
    ("nummultiply", 0x6A),
    ("numdivide", 0x6F),
    ("numdecimal", 0x6E),
    ("numenter", 0x0D),
];

const NAMED_SYMBOLS: &[(&str, char)] = &[
    ("plus", '+'),
    ("minus", '-'),
    ("equal", '='),
    ("equals", '='),
    ("comma", ','),
    ("period", '.'),
    ("dot", '.'),
    ("slash", '/'),
    ("backslash", '\\'),
    ("semicolon", ';'),
    ("quote", '\''),
    ("backtick", '`'),
    ("grave", '`'),
    ("bracketleft", '['),
    ("bracketright", ']'),
];

/// Returns the key and whether the character needs Shift on the current layout.
fn key_vk(name: &str) -> Option<(u16, bool)> {
    if let Some((_, vk)) = NAMED_KEYS.iter().find(|(n, _)| *n == name) {
        return Some((*vk, false));
    }
    if let Some(n) = name.strip_prefix('f').and_then(|d| d.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then_some((0x70 + n - 1, false));
    }
    if let Some(n) = name.strip_prefix("num").and_then(|d| d.parse::<u16>().ok()) {
        return (n <= 9).then_some((0x60 + n, false));
    }
    let symbol = NAMED_SYMBOLS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| *c);
    let mut chars = name.chars();
    let c = symbol.or_else(|| chars.next().filter(|_| chars.next().is_none()))?;
    if c.is_ascii_alphanumeric() {
        return Some((c.to_ascii_uppercase() as u16, false));
    }
    let mut units = [0u16; 2];
    if c.encode_utf16(&mut units).len() != 1 {
        return None;
    }
    let scan = unsafe { VkKeyScanW(units[0]) };
    if scan == -1 {
        return None;
    }
    let (vk, state) = ((scan as u16) & 0xFF, (scan as u16) >> 8);
    // AltGr characters are text, not shortcuts.
    (state & !1 == 0).then_some((vk, state & 1 != 0))
}

pub fn parse_chord(raw: &str) -> Result<Chord, String> {
    let spec = raw.trim().to_lowercase();
    let unknown = || format!("Tombol '{}' tidak dikenali.", raw.trim());
    if spec.is_empty() {
        return Err("Tombol kosong.".to_string());
    }
    // "ctrl++" and "+" name the plus key itself.
    let (head, last) = if spec == "+" {
        ("", "+".to_string())
    } else if let Some(h) = spec.strip_suffix("++") {
        (h, "+".to_string())
    } else {
        match spec.rsplit_once('+') {
            Some((h, l)) => (h, l.trim().to_string()),
            None => ("", spec.clone()),
        }
    };
    let mut mods: Vec<u16> = Vec::new();
    for part in head.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        let vk = modifier_vk(part).ok_or_else(unknown)?;
        if !mods.contains(&vk) {
            mods.push(vk);
        }
    }
    if let Some(vk) = modifier_vk(&last) {
        return Ok(Chord { mods, key: vk });
    }
    let (key, needs_shift) = key_vk(&last).ok_or_else(unknown)?;
    // Ctrl++ is written with the plus sign but apps bind it to the unshifted key.
    if needs_shift && mods.is_empty() {
        mods.push(VK_SHIFT);
    }
    Ok(Chord { mods, key })
}

/// `"Ctrl+K Ctrl+S"` is two chords in a row.
pub fn parse_sequence(spec: &str) -> Result<Vec<Chord>, String> {
    let mut joined = String::with_capacity(spec.len());
    for part in spec.trim().replace(',', " , ").split_whitespace() {
        // Keep "ctrl + s" together and drop the comma in "ctrl+k, ctrl+s".
        if part == "," {
            joined.push(' ');
            continue;
        }
        if !(joined.is_empty() || joined.ends_with(' ') || joined.ends_with('+') || part.starts_with('+')) {
            joined.push(' ');
        }
        joined.push_str(part);
    }
    if joined.trim().is_empty() {
        return parse_chord(spec.trim()).map(|c| vec![c]);
    }
    let chords = joined
        .split_whitespace()
        .map(parse_chord)
        .collect::<Result<Vec<_>, _>>()?;
    if chords.len() > MAX_CHORDS {
        return Err(format!("Maksimal {MAX_CHORDS} kombinasi tombol sekali kirim."));
    }
    Ok(chords)
}

impl Chord {
    /// Same spelling for every alias, so safety lists only need one entry per shortcut.
    pub fn canonical(&self) -> String {
        let mut out = String::new();
        for m in [VK_CTRL, VK_ALT, VK_SHIFT, VK_WIN] {
            if self.mods.contains(&m) {
                out.push_str(modifier_name(m));
                out.push('+');
            }
        }
        if let Some((name, _)) = NAMED_KEYS.iter().find(|(_, vk)| *vk == self.key) {
            out.push_str(name);
        } else if (0x70..0x88).contains(&self.key) {
            out.push_str(&format!("f{}", self.key - 0x70 + 1));
        } else if matches!(self.key, VK_CTRL | VK_SHIFT | VK_ALT | VK_WIN) {
            out.push_str(modifier_name(self.key));
        } else if let Some(c) = char::from_u32(self.key as u32).filter(|c| c.is_ascii_alphanumeric()) {
            out.push(c.to_ascii_lowercase());
        } else {
            out.push_str(&format!("vk{:02x}", self.key));
        }
        out
    }

    /// True for keys that put a character (or the clipboard) into a text field.
    pub fn enters_text(&self) -> bool {
        let paste = matches!(self.canonical().as_str(), "ctrl+v" | "ctrl+shift+v" | "shift+insert");
        let plain = self.mods.iter().all(|m| *m == VK_SHIFT);
        let printable = matches!(self.key, 0x20 | 0x30..=0x5A | 0x60..=0x6F | 0xBA..=0xE2)
            || self.key == 0x0D;
        paste || (plain && printable)
    }
}

/// Shortcuts that would sidestep the approval card or lock the user out.
fn refuse_reason(c: &Chord) -> Option<&'static str> {
    match c.canonical().as_str() {
        "win+r" | "win+x" => Some("Pakai open_app untuk membuka aplikasi, bukan dialog Run."),
        "win+l" => Some("Mengunci layar tidak diizinkan."),
        "ctrl+alt+delete" => Some("Windows tidak menerima Ctrl+Alt+Del dari program."),
        _ => None,
    }
}

fn is_extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2C..=0x2E | 0x5B..=0x5D | 0x6F)
}

fn key_event(vk: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if is_extended(vk) {
        // Without this flag Windows reads arrows as the numeric keypad and drops a held Shift.
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: SELABAR_SYNTHETIC_INPUT_TAG,
            },
        },
    }
}

fn mouse_event(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: SELABAR_SYNTHETIC_INPUT_TAG,
            },
        },
    }
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err("Windows menolak input. Jendela itu mungkin berjalan sebagai administrator.".to_string())
    }
}

/// Holds modifiers down and always releases them, including on an early return.
struct HeldKeys(Vec<u16>);

impl HeldKeys {
    fn press(vks: &[u16]) -> Result<Self, String> {
        let held = Self(vks.to_vec());
        if !vks.is_empty() {
            send(&vks.iter().map(|v| key_event(*v, false)).collect::<Vec<_>>())?;
            std::thread::sleep(Duration::from_millis(12));
        }
        Ok(held)
    }
}

impl Drop for HeldKeys {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            let ups: Vec<INPUT> = self.0.iter().rev().map(|v| key_event(*v, true)).collect();
            let _ = send(&ups);
        }
    }
}

/// Waits for the user to let go of modifiers (push-to-talk ends with some still down). Otherwise
/// our Delete would arrive as Shift+Delete.
fn wait_for_free_modifiers() -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_millis(900);
    loop {
        let held = [VK_CTRL, VK_SHIFT, VK_ALT, VK_WIN, 0x5C]
            .iter()
            .any(|v| unsafe { GetAsyncKeyState(*v as i32) } < 0);
        if !held {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Kamu masih menahan Ctrl/Shift/Alt/Win. Lepas dulu, lalu ulangi.".to_string());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Sends a shortcut or a sequence of shortcuts, `times` times.
pub fn send_keys(spec: &str, times: u32) -> Result<(), String> {
    let chords = parse_sequence(spec)?;
    if let Some(why) = chords.iter().find_map(refuse_reason) {
        return Err(why.to_string());
    }
    wait_for_free_modifiers()?;
    for round in 0..times.clamp(1, MAX_REPEAT) {
        for (i, c) in chords.iter().enumerate() {
            if round > 0 || i > 0 {
                std::thread::sleep(Duration::from_millis(28));
            }
            let mut batch: Vec<INPUT> = c.mods.iter().map(|m| key_event(*m, false)).collect();
            batch.push(key_event(c.key, false));
            batch.push(key_event(c.key, true));
            batch.extend(c.mods.iter().rev().map(|m| key_event(*m, true)));
            send(&batch)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    fn flags(self) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
        match self {
            Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        }
    }
}

/// Modifiers from a tool argument such as `"ctrl+shift"`.
pub fn parse_modifiers(raw: &str) -> Result<Vec<u16>, String> {
    let mut out = Vec::new();
    for part in raw
        .to_lowercase()
        .split(['+', ',', ' '])
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let vk = modifier_vk(part).ok_or_else(|| format!("'{part}' bukan tombol modifier."))?;
        if !out.contains(&vk) {
            out.push(vk);
        }
    }
    Ok(out)
}

/// Moves the real cursor as a mouse would, so apps get move events and not only a new position.
pub fn cursor_pos() -> (i32, i32) {
    let _px = PhysicalPixels::enter();
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetPhysicalCursorPos(&mut p);
    }
    (p.x, p.y)
}

pub fn move_to(x: i32, y: i32) {
    let _px = PhysicalPixels::enter();
    unsafe {
        let (vx, vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (vw, vh) = (
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2) as i64,
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2) as i64,
        );
        let abs = |v: i32, o: i32, span: i64| {
            ((((v - o) as i64) * 65536 + 32768) / span).clamp(0, 65535) as i32
        };
        let _ = send(&[mouse_event(
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            abs(x, vx, vw),
            abs(y, vy, vh),
            0,
        )]);
        // Absolute coordinates round to 1/65536 of the desktop. Land on the exact pixel.
        let _ = SetCursorPos(x, y);
    }
}

/// Presses at the current cursor position. `count` 2 is a double click, 3 selects a line.
pub fn click_here(button: Button, count: u32, mods: &[u16]) -> Result<(), String> {
    let _held = HeldKeys::press(mods)?;
    let (down, up) = button.flags();
    for i in 0..count.clamp(1, 3) {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(45));
        }
        send(&[mouse_event(down, 0, 0, 0)])?;
        std::thread::sleep(Duration::from_millis(18));
        send(&[mouse_event(up, 0, 0, 0)])?;
    }
    Ok(())
}

pub fn click_at(x: i32, y: i32, button: Button, count: u32, mods: &[u16]) -> Result<(), String> {
    move_to(x, y);
    std::thread::sleep(Duration::from_millis(12));
    click_here(button, count, mods)
}

pub fn hold_at(x: i32, y: i32, ms: u64, mods: &[u16]) -> Result<(), String> {
    move_to(x, y);
    let _held = HeldKeys::press(mods)?;
    let _button = HeldButton::press(Button::Left)?;
    std::thread::sleep(Duration::from_millis(ms.clamp(200, 5_000)));
    Ok(())
}

struct HeldButton(Button);

impl HeldButton {
    fn press(b: Button) -> Result<Self, String> {
        send(&[mouse_event(b.flags().0, 0, 0, 0)])?;
        Ok(Self(b))
    }
}

impl Drop for HeldButton {
    fn drop(&mut self) {
        let _ = send(&[mouse_event(self.0.flags().1, 0, 0, 0)]);
    }
}

/// Points the cursor passes through on a drag, one per ~8 ms, easing in and out.
pub fn drag_points(path: &[(i32, i32)], total_ms: u64) -> Vec<(i32, i32)> {
    let segs: Vec<f64> = path
        .windows(2)
        .map(|w| (((w[1].0 - w[0].0) as f64).powi(2) + ((w[1].1 - w[0].1) as f64).powi(2)).sqrt())
        .collect();
    let length: f64 = segs.iter().sum();
    let Some(&last) = path.last() else {
        return Vec::new();
    };
    if length < 1.0 {
        return vec![last];
    }
    let steps = (total_ms / 8).clamp(8, 400) as usize;
    let mut out: Vec<(i32, i32)> = Vec::with_capacity(steps);
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        // A path with corners is a drawing: keep a steady speed so every corner is hit.
        let eased = if path.len() == 2 { t * t * (3.0 - 2.0 * t) } else { t };
        let mut left = eased * length;
        let mut at = last;
        for (s, w) in segs.iter().zip(path.windows(2)) {
            if left <= *s {
                let f = if *s > 0.0 { left / s } else { 0.0 };
                at = (
                    (w[0].0 as f64 + (w[1].0 - w[0].0) as f64 * f).round() as i32,
                    (w[0].1 as f64 + (w[1].1 - w[0].1) as f64 * f).round() as i32,
                );
                break;
            }
            left -= s;
        }
        if out.last() != Some(&at) {
            out.push(at);
        }
    }
    if out.last() != Some(&last) {
        out.push(last);
    }
    out
}

/// Drags along `path`. Timeline clips, sliders and drop targets need the moves in between, a short
/// rest before the release, or both.
pub fn drag(path: &[(i32, i32)], mods: &[u16], duration_ms: Option<u64>) -> Result<(), String> {
    let (Some(&start), true) = (path.first(), path.len() >= 2) else {
        return Err("Seret membutuhkan titik awal dan tujuan.".to_string());
    };
    let length: f64 = path
        .windows(2)
        .map(|w| (((w[1].0 - w[0].0) as f64).powi(2) + ((w[1].1 - w[0].1) as f64).powi(2)).sqrt())
        .sum();
    let ms = duration_ms
        .unwrap_or((length * 0.7) as u64)
        .clamp(220, 4_000);
    move_to(start.0, start.1);
    std::thread::sleep(Duration::from_millis(40));
    let _held = HeldKeys::press(mods)?;
    let _button = HeldButton::press(Button::Left)?;
    std::thread::sleep(Duration::from_millis(60));
    let points = drag_points(path, ms);
    let gap = Duration::from_micros(ms * 1000 / points.len().max(1) as u64);
    for (x, y) in points {
        // Two hands on one mouse drop the object anywhere. Let go as soon as the user takes over.
        if crate::backend::user_input::moved() {
            return Err("Seret dilepas di tengah jalan karena pengguna memegang mouse. Lihat screenshot sebelum mengulang; ctrl+z kalau objeknya terlanjur pindah.".to_string());
        }
        move_to(x, y);
        std::thread::sleep(gap);
    }
    std::thread::sleep(Duration::from_millis(90));
    Ok(())
}

pub fn wheel(dir: &str, pages: f32, mods: &[u16]) -> Result<(), String> {
    let notches = (pages.max(0.1) * 5.0).round().max(1.0) as i32;
    let (flags, step) = match dir.to_ascii_lowercase().as_str() {
        "up" => (MOUSEEVENTF_WHEEL, 120),
        "right" => (MOUSEEVENTF_HWHEEL, 120),
        "left" => (MOUSEEVENTF_HWHEEL, -120),
        _ => (MOUSEEVENTF_WHEEL, -120),
    };
    let _held = HeldKeys::press(mods)?;
    if mods.is_empty() {
        return send(&[mouse_event(flags, 0, 0, step * notches)]);
    }
    // Canvas zoom (Ctrl+wheel) counts events, not their size.
    for _ in 0..notches {
        send(&[mouse_event(flags, 0, 0, step)])?;
        std::thread::sleep(Duration::from_millis(16));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon(s: &str) -> String {
        parse_chord(s).unwrap().canonical()
    }

    #[test]
    fn every_editing_shortcut_the_agent_needs_is_accepted() {
        for k in [
            "ctrl+x", "ctrl+y", "ctrl+b", "ctrl+i", "ctrl+u", "ctrl+d", "ctrl+g", "ctrl+j", "ctrl+f",
            "ctrl+h", "ctrl+n", "ctrl+o", "ctrl+p", "ctrl+e", "ctrl+shift+z", "ctrl+shift+s",
            "ctrl+shift+e", "ctrl+alt+i", "ctrl+home", "ctrl+end", "shift+left", "ctrl+shift+right",
            "shift+end", "f2", "f12", "alt+enter", "ctrl+enter", "shift+enter", "v", "b", "[", "]",
            "ctrl+]", "ctrl+/", "ctrl++", "ctrl+-", "ctrl+=", "ctrl+0", "insert", "win+d", "win+left",
            "alt+tab", "ctrl+plus", "ctrl+minus",
        ] {
            assert!(parse_chord(k).is_ok(), "{k} ditolak");
        }
    }

    #[test]
    fn aliases_and_spacing_give_one_spelling() {
        assert_eq!(canon("Alt + F4"), "alt+f4");
        assert_eq!(canon("Control+Q"), "ctrl+q");
        assert_eq!(canon("cmd+s"), "ctrl+s");
        assert_eq!(canon("Shift+Del"), "shift+delete");
        assert_eq!(canon("shift+ctrl+z"), "ctrl+shift+z");
        assert_eq!(canon("Return"), "enter");
        assert_eq!(canon("PageDown"), canon("pgdn"));
        assert_eq!(parse_chord("ctrl++").unwrap().key, parse_chord("ctrl+=").unwrap().key);
    }

    #[test]
    fn sequences_split_but_spaced_chords_stay_together() {
        let names = |s: &str| {
            parse_sequence(s).unwrap().iter().map(Chord::canonical).collect::<Vec<_>>()
        };
        assert_eq!(names("ctrl+k ctrl+s"), ["ctrl+k", "ctrl+s"]);
        assert_eq!(names("ctrl+k, ctrl+s"), ["ctrl+k", "ctrl+s"]);
        assert_eq!(names("ctrl + s"), ["ctrl+s"]);
        assert_eq!(names("down down enter"), ["down", "down", "enter"]);
        assert_eq!(parse_sequence(",").unwrap().len(), 1);
        assert!(parse_sequence("bukan_tombol").is_err());
        assert!(parse_sequence("").is_err());
        assert!(parse_sequence(&"a ".repeat(MAX_CHORDS + 1)).is_err());
    }

    #[test]
    fn risky_system_shortcuts_are_refused_before_anything_is_sent() {
        for k in ["win+r", "Win + X", "win+l", "ctrl+alt+del", "a win+r"] {
            assert!(send_keys(k, 1).is_err(), "{k}");
        }
    }

    #[test]
    fn text_keys_are_told_apart_from_shortcuts() {
        for k in ["a", "shift+a", "enter", "space", "1", ".", "ctrl+v", "shift+insert"] {
            assert!(parse_chord(k).unwrap().enters_text(), "{k}");
        }
        for k in ["ctrl+c", "esc", "up", "ctrl+s", "f5", "tab", "alt+f4"] {
            assert!(!parse_chord(k).unwrap().enters_text(), "{k}");
        }
    }

    #[test]
    fn drag_moves_gradually_and_ends_exactly_on_target() {
        let p = drag_points(&[(100, 100), (900, 500)], 400);
        assert!(p.len() > 20);
        assert_eq!(*p.last().unwrap(), (900, 500));
        for w in p.windows(2) {
            assert!((w[1].0 - w[0].0).abs() < 60, "lompatan terlalu besar: {w:?}");
        }
        let bent = drag_points(&[(0, 0), (100, 0), (100, 100)], 400);
        assert!(bent.iter().any(|(x, y)| (*x - 100).abs() <= 3 && *y <= 3));
        assert_eq!(*bent.last().unwrap(), (100, 100));
        assert_eq!(drag_points(&[(5, 5), (5, 5)], 200), vec![(5, 5)]);
    }

    #[test]
    fn modifiers_parse_from_common_spellings() {
        assert_eq!(parse_modifiers("ctrl+shift").unwrap(), [VK_CTRL, VK_SHIFT]);
        assert_eq!(parse_modifiers("Ctrl, Alt").unwrap(), [VK_CTRL, VK_ALT]);
        assert!(parse_modifiers("").unwrap().is_empty());
        assert!(parse_modifiers("ctrl+z").is_err());
    }
}

//! Streaming line-by-line action DSL parser and microsecond safety classifier.

#[derive(Debug, Clone, PartialEq)]
pub enum DslCommand {
    PressElem(u32),
    ClickElem(u32),
    TypeElem { id: u32, text: String },
    FocusElem(u32),
    ClickXY(i32, i32),
    DoubleClickXY(i32, i32),
    DragXY(i32, i32, i32, i32),
    Scroll { dir: String, amount: i32 },
    Key(String),
    GuideElem { id: u32, label: String, detail: String },
    GuideXY { x: i32, y: i32, label: String, detail: String },
    GuideClear,
    Point(String),
    WaitMs(u64),
    Say(String),
    Done(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyVerdict {
    SafeFastPath,
    CountdownConfirm {
        label: String,
        reason: String,
        secs: u32,
        auto_confirm: bool,
    },
    NeedsApproval {
        reason: String,
    },
}

const DESTRUCTIVE_KEYS: &[&str] = &["alt+f4", "shift+delete", "ctrl+q", "ctrl+alt+delete"];

/// `canonical` comes from [`crate::backend::input::Chord::canonical`]. Delete is a normal editing
/// key everywhere except in Explorer, where it removes files.
pub fn is_destructive_key(canonical: &str, app: &str) -> bool {
    DESTRUCTIVE_KEYS.contains(&canonical)
        || (app.eq_ignore_ascii_case("explorer") && matches!(canonical, "delete" | "ctrl+d"))
}

/// Buttons that spend money, remove an account or change the system. Undoable edits such as
/// "Delete layer" or "Format cells" are left out, or every editing task would stop to ask.
const IRREVERSIBLE: &[&str] = &[
    "bayar", "pay now", "pay with", "checkout", "place order", "buat pesanan", "buy now", "beli sekarang",
    "beli langsung", "kirim uang", "send money", "transfer sekarang", "konfirmasi transfer", "confirm payment",
    "konfirmasi pembayaran", "berlangganan sekarang", "subscribe and pay", "hapus akun", "delete account",
    "delete repository", "hapus permanen", "delete permanently", "permanently delete", "kosongkan recycle bin",
    "empty recycle bin", "uninstall", "copot pemasangan", "factory reset", "reset this pc", "reset pc ini",
    "format disk", "format drive", "quick format", "shut down", "matikan komputer", "revoke",
    // Granting access to an account or device.
    "authorize", "grant access", "izinkan akses", "beri akses",
];

pub fn irreversible_label(label: &str) -> Option<&'static str> {
    let low = label.to_lowercase();
    if matches!(low.trim(), "pay" | "buy" | "beli" | "transfer") {
        return Some("pembayaran");
    }
    IRREVERSIBLE.iter().copied().find(|s| low.contains(s))
}

#[derive(Debug, Default)]
pub struct LineCommandParser {
    buf: String,
    in_fence: bool,
}

impl LineCommandParser {
    pub fn new() -> Self {
        Self {
            buf: String::new(),
            in_fence: false,
        }
    }

    pub fn push_chunk(&mut self, delta: &str) -> Vec<DslCommand> {
        self.buf.push_str(delta);
        let mut out = Vec::new();

        while let Some(nl_pos) = self.buf.find('\n') {
            let line = self.buf[..nl_pos].trim_end_matches('\r').to_string();
            self.buf.drain(..=nl_pos);
            if let Some(cmd) = self.process_line(&line) {
                out.push(cmd);
            }
        }
        out
    }

    pub fn finish(&mut self) -> Vec<DslCommand> {
        let mut out = Vec::new();
        if !self.buf.is_empty() {
            let rem = std::mem::take(&mut self.buf);
            for line in rem.lines() {
                if let Some(cmd) = self.process_line(line) {
                    out.push(cmd);
                }
            }
        }
        out
    }

    fn process_line(&mut self, line: &str) -> Option<DslCommand> {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            self.in_fence = !self.in_fence;
            return None;
        }
        parse_dsl_line(trimmed)
    }
}

fn tokenize_dsl(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();

    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || c == ',' {
            chars.next();
            continue;
        }
        if c == '"' {
            chars.next();
            let mut s = String::new();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    match chars.next() {
                        Some('"') => s.push('"'),
                        Some('\\') => s.push('\\'),
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        Some(other) => {
                            s.push('\\');
                            s.push(other);
                        }
                        None => break,
                    }
                } else if ch == '"' {
                    break;
                } else {
                    s.push(ch);
                }
            }
            tokens.push(s);
        } else {
            let mut tok = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() || ch == ',' {
                    break;
                }
                tok.push(ch);
                chars.next();
            }
            if !tok.is_empty() {
                tokens.push(tok);
            }
        }
    }
    tokens
}

fn parse_elem_id(tok: &str) -> Option<u32> {
    tok.strip_prefix('#')?.parse::<u32>().ok()
}

pub fn parse_dsl_line(line: &str) -> Option<DslCommand> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("```") || trimmed.starts_with("//") {
        return None;
    }
    if trimmed.starts_with('#') {
        let second = trimmed.chars().nth(1);
        if second.map(|c| c.is_whitespace() || c == '#').unwrap_or(true) {
            return None;
        }
    }

    let tokens = tokenize_dsl(trimmed);
    let verb = tokens.first()?.to_ascii_lowercase();

    match verb.as_str() {
        "press" => {
            let id = parse_elem_id(tokens.get(1)?)?;
            Some(DslCommand::PressElem(id))
        }
        "focus" => {
            let id = parse_elem_id(tokens.get(1)?)?;
            Some(DslCommand::FocusElem(id))
        }
        "click" => {
            let arg1 = tokens.get(1)?;
            if let Some(id) = parse_elem_id(arg1) {
                Some(DslCommand::ClickElem(id))
            } else {
                let x = arg1.parse::<i32>().ok()?;
                let y = tokens.get(2)?.parse::<i32>().ok()?;
                Some(DslCommand::ClickXY(x, y))
            }
        }
        "double_click" | "doubleclick" => {
            let x = tokens.get(1)?.parse::<i32>().ok()?;
            let y = tokens.get(2)?.parse::<i32>().ok()?;
            Some(DslCommand::DoubleClickXY(x, y))
        }
        "drag" => {
            let x1 = tokens.get(1)?.parse::<i32>().ok()?;
            let y1 = tokens.get(2)?.parse::<i32>().ok()?;
            let x2 = tokens.get(3)?.parse::<i32>().ok()?;
            let y2 = tokens.get(4)?.parse::<i32>().ok()?;
            Some(DslCommand::DragXY(x1, y1, x2, y2))
        }
        "type" => {
            let id = parse_elem_id(tokens.get(1)?)?;
            let text = tokens.get(2)?.clone();
            Some(DslCommand::TypeElem { id, text })
        }
        "scroll" => {
            let dir = tokens.get(1)?.to_ascii_lowercase();
            if !matches!(dir.as_str(), "up" | "down" | "left" | "right") {
                return None;
            }
            let amount = tokens
                .get(2)
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(3)
                .max(1);
            Some(DslCommand::Scroll { dir, amount })
        }
        "key" => {
            let key = tokens.get(1)?.trim().to_string();
            if key.is_empty() {
                None
            } else {
                Some(DslCommand::Key(key))
            }
        }
        "guide_clear" => Some(DslCommand::GuideClear),
        "guide" => {
            let arg1 = tokens.get(1)?;
            if let Some(id) = parse_elem_id(arg1) {
                let label = tokens.get(2).cloned().unwrap_or_default();
                let detail = tokens.get(3).cloned().unwrap_or_default();
                Some(DslCommand::GuideElem { id, label, detail })
            } else {
                let x = arg1.parse::<i32>().ok()?;
                let y = tokens.get(2)?.parse::<i32>().ok()?;
                let label = tokens.get(3).cloned().unwrap_or_default();
                let detail = tokens.get(4).cloned().unwrap_or_default();
                Some(DslCommand::GuideXY {
                    x,
                    y,
                    label,
                    detail,
                })
            }
        }
        "point" => {
            let text = tokens.get(1)?.clone();
            Some(DslCommand::Point(text))
        }
        "wait" => {
            let ms = tokens.get(1)?.parse::<u64>().ok()?;
            Some(DslCommand::WaitMs(ms))
        }
        "say" => {
            let text = tokens.get(1).cloned().unwrap_or_default();
            Some(DslCommand::Say(text))
        }
        "done" => {
            let text = tokens.get(1).cloned().unwrap_or_default();
            Some(DslCommand::Done(text))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_parser_across_split_chunks() {
        let mut p = LineCommandParser::new();
        assert!(p.push_chunk("```dsl\npress ").is_empty());
        let c1 = p.push_chunk("#4\ntype #1 \"hello \\\"world\\\"");
        assert_eq!(c1, vec![DslCommand::PressElem(4)]);
        let c2 = p.push_chunk("\"\n# comment line\n// another\nscroll up\n```");
        assert_eq!(
            c2,
            vec![
                DslCommand::TypeElem {
                    id: 1,
                    text: "hello \"world\"".to_string(),
                },
                DslCommand::Scroll {
                    dir: "up".to_string(),
                    amount: 3,
                },
            ]
        );
        assert!(p.finish().is_empty());
    }

    #[test]
    fn parse_all_commands() {
        assert_eq!(parse_dsl_line("click #7"), Some(DslCommand::ClickElem(7)));
        assert_eq!(
            parse_dsl_line("click 100 200"),
            Some(DslCommand::ClickXY(100, 200))
        );
        assert_eq!(
            parse_dsl_line("doubleclick 50 60"),
            Some(DslCommand::DoubleClickXY(50, 60))
        );
        assert_eq!(
            parse_dsl_line("drag 1 2 3 4"),
            Some(DslCommand::DragXY(1, 2, 3, 4))
        );
        assert_eq!(
            parse_dsl_line("guide #4 \"Export\" \"Click here\""),
            Some(DslCommand::GuideElem {
                id: 4,
                label: "Export".to_string(),
                detail: "Click here".to_string(),
            })
        );
        assert_eq!(
            parse_dsl_line("guide 120 340 \"Menu\""),
            Some(DslCommand::GuideXY {
                x: 120,
                y: 340,
                label: "Menu".to_string(),
                detail: String::new(),
            })
        );
        assert_eq!(parse_dsl_line("guide_clear"), Some(DslCommand::GuideClear));
        assert_eq!(
            parse_dsl_line("point \"Click Apply\""),
            Some(DslCommand::Point("Click Apply".to_string()))
        );
        assert_eq!(parse_dsl_line("wait 400"), Some(DslCommand::WaitMs(400)));
        assert_eq!(
            parse_dsl_line("say \"Halo\""),
            Some(DslCommand::Say("Halo".to_string()))
        );
        assert_eq!(
            parse_dsl_line("done \"Selesai\""),
            Some(DslCommand::Done("Selesai".to_string()))
        );
    }

    #[test]
    fn only_shortcuts_that_close_or_delete_are_destructive() {
        let risky = |k: &str, app: &str| {
            is_destructive_key(&crate::backend::input::parse_chord(k).unwrap().canonical(), app)
        };
        for k in ["Alt+F4", "shift+del", "Control + Q"] {
            assert!(risky(k, "chrome"), "{k}");
        }
        for k in ["enter", "ctrl+t", "ctrl+z", "delete", "ctrl+d", "ctrl+x"] {
            assert!(!risky(k, "photoshop"), "{k}");
        }
        assert!(risky("delete", "explorer") && risky("ctrl+d", "Explorer"));
        assert!(!risky("ctrl+c", "explorer"));
    }

    #[test]
    fn irreversible_buttons_ask_but_editing_buttons_do_not() {
        for l in ["Bayar Sekarang", "Pay", "Place order", "Delete account", "Hapus Permanen", "Uninstall"] {
            assert!(irreversible_label(l).is_some(), "{l}");
        }
        for l in [
            "Search", "Delete layer", "Hapus klip", "Format Cells", "Format Painter", "Reset view", "Payment history",
            "Remove background", "Show password", "Cari tiket", "Transfer learning", "",
        ] {
            assert!(irreversible_label(l).is_none(), "{l}");
        }
    }
}

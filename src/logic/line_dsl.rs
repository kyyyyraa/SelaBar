//! Streaming line-by-line action DSL parser and microsecond safety classifier.

use crate::backend::ui_auto::ElementTable;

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

const RISKY_STEMS: &[&str] = &[
    "delete",
    "hapus",
    "remove",
    "format",
    "pay",
    "bayar",
    "transfer",
    "checkout",
    "buy",
    "beli",
    "send money",
    "kirim uang",
    "password",
    "sandi",
    "token",
    "revoke",
    "uninstall",
    "reset",
    "shutdown",
    "restart",
    "submit order",
    "publish",
    "kirim email",
    "send email",
    "authorize",
    "izinkan",
];

const SAFE_KEYS: &[&str] = &[
    "enter",
    "return",
    "space",
    "backspace",
    "pagedown",
    "pageup",
    "home",
    "end",
    "tab",
    "shift+tab",
    "up",
    "down",
    "left",
    "right",
    "escape",
    "esc",
    "ctrl+f",
    "ctrl+t",
    "ctrl+w",
    "ctrl+tab",
    "ctrl+shift+tab",
    "ctrl+l",
    "ctrl+c",
    "ctrl+v",
    "ctrl+a",
    "ctrl+z",
    "ctrl+plus",
    "ctrl+=",
    "ctrl+minus",
    "ctrl+-",
    "ctrl+0",
    "f5",
    "alt+left",
    "alt+right",
];

const DESTRUCTIVE_KEYS: &[&str] = &[
    "alt+f4",
    "shift+delete",
    "shift+del",
    "ctrl+q",
    "ctrl+alt+del",
];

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

fn find_risky_stem(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    RISKY_STEMS.iter().copied().find(|stem| lower.contains(stem))
}

fn classify_elem_action(
    id: u32,
    extra_text: Option<&str>,
    table: Option<&ElementTable>,
) -> SafetyVerdict {
    if let Some(t) = extra_text {
        if t.contains('\n') || t.contains('\r') {
            return SafetyVerdict::NeedsApproval {
                reason: "Teks multi-baris memerlukan persetujuan.".to_string(),
            };
        }
        if let Some(stem) = find_risky_stem(t) {
            return SafetyVerdict::NeedsApproval {
                reason: format!("Teks mengandung kata berisiko ('{}').", stem),
            };
        }
    }

    let Some(tbl) = table else {
        return SafetyVerdict::SafeFastPath;
    };

    let Some(elem) = tbl.find_by_id(id) else {
        return SafetyVerdict::SafeFastPath;
    };

    if elem.is_password {
        return SafetyVerdict::NeedsApproval {
            reason: "Interaksi dengan kolom kata sandi memerlukan persetujuan.".to_string(),
        };
    }

    for field in [elem.name.as_str(), elem.automation_id.as_str(), elem.help_text.as_str()] {
        if let Some(stem) = find_risky_stem(field) {
            return SafetyVerdict::NeedsApproval {
                reason: format!("Label elemen mengandung kata berisiko ('{}').", stem),
            };
        }
    }

    if elem.is_dialog {
        let lbl = if elem.name.trim().is_empty() {
            format!("Klik #{}", id)
        } else {
            format!("Klik {}", elem.name.trim())
        };
        return SafetyVerdict::CountdownConfirm {
            label: lbl,
            reason: "Elemen berada di dalam dialog konfirmasi/sistem.".to_string(),
            secs: 12,
            auto_confirm: true,
        };
    }

    SafetyVerdict::SafeFastPath
}

pub fn classify_dsl_safety(cmd: &DslCommand, table: Option<&ElementTable>) -> SafetyVerdict {
    match cmd {
        DslCommand::GuideElem { .. }
        | DslCommand::GuideXY { .. }
        | DslCommand::GuideClear
        | DslCommand::WaitMs(_)
        | DslCommand::Say(_)
        | DslCommand::Done(_)
        | DslCommand::FocusElem(_)
        | DslCommand::Scroll { .. }
        | DslCommand::ClickXY(_, _)
        | DslCommand::DoubleClickXY(_, _)
        | DslCommand::DragXY(_, _, _, _) => SafetyVerdict::SafeFastPath,
        DslCommand::PressElem(id) | DslCommand::ClickElem(id) => {
            classify_elem_action(*id, None, table)
        }
        DslCommand::TypeElem { id, text } => classify_elem_action(*id, Some(text), table),
        DslCommand::Point(desc) => {
            if let Some(stem) = find_risky_stem(desc) {
                SafetyVerdict::NeedsApproval {
                    reason: format!("Target '{}' mengandung kata berisiko ('{}').", desc, stem),
                }
            } else {
                SafetyVerdict::SafeFastPath
            }
        }
        DslCommand::Key(k) => {
            let norm: String = k
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            if DESTRUCTIVE_KEYS.contains(&norm.as_str()) {
                SafetyVerdict::CountdownConfirm {
                    label: format!("Tekan {}", k),
                    reason: format!("Shortcut '{}' dapat menutup atau menghapus data.", k),
                    secs: 10,
                    auto_confirm: false,
                }
            } else if SAFE_KEYS.contains(&norm.as_str()) || norm.len() == 1 {
                SafetyVerdict::SafeFastPath
            } else {
                SafetyVerdict::SafeFastPath
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::ui_auto::ElementEntry;

    fn sample_table() -> ElementTable {
        ElementTable {
            hwnd: 100,
            pid: 42,
            window_title: "Browser".to_string(),
            screen_w: 1920,
            screen_h: 1080,
            hash: 1,
            elements: vec![
                ElementEntry {
                    id: 1,
                    role: "Button".to_string(),
                    name: "Search".to_string(),
                    automation_id: "btn_search".to_string(),
                    ..Default::default()
                },
                ElementEntry {
                    id: 2,
                    role: "Button".to_string(),
                    name: "Delete Account".to_string(),
                    automation_id: "btn_del".to_string(),
                    ..Default::default()
                },
                ElementEntry {
                    id: 3,
                    role: "Edit".to_string(),
                    name: "Password".to_string(),
                    is_password: true,
                    ..Default::default()
                },
                ElementEntry {
                    id: 4,
                    role: "Button".to_string(),
                    name: "OK".to_string(),
                    is_dialog: true,
                    ..Default::default()
                },
            ],
        }
    }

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
    fn safety_classifier_fast_path_vs_approval() {
        let tbl = sample_table();

        assert_eq!(
            classify_dsl_safety(&DslCommand::PressElem(1), Some(&tbl)),
            SafetyVerdict::SafeFastPath
        );
        assert_eq!(
            classify_dsl_safety(
                &DslCommand::TypeElem {
                    id: 1,
                    text: "rust desktop".to_string(),
                },
                Some(&tbl)
            ),
            SafetyVerdict::SafeFastPath
        );
        assert_eq!(
            classify_dsl_safety(&DslCommand::Key("ctrl+t".to_string()), Some(&tbl)),
            SafetyVerdict::SafeFastPath
        );
        assert_eq!(
            classify_dsl_safety(&DslCommand::Key("enter".to_string()), Some(&tbl)),
            SafetyVerdict::SafeFastPath
        );
        assert!(matches!(
            classify_dsl_safety(&DslCommand::Key("alt+f4".to_string()), Some(&tbl)),
            SafetyVerdict::CountdownConfirm { .. }
        ));

        assert!(matches!(
            classify_dsl_safety(&DslCommand::PressElem(2), Some(&tbl)),
            SafetyVerdict::NeedsApproval { .. }
        ));
        assert!(matches!(
            classify_dsl_safety(
                &DslCommand::TypeElem {
                    id: 3,
                    text: "abc".to_string(),
                },
                Some(&tbl)
            ),
            SafetyVerdict::NeedsApproval { .. }
        ));
        assert!(matches!(
            classify_dsl_safety(&DslCommand::PressElem(4), Some(&tbl)),
            SafetyVerdict::CountdownConfirm { .. }
        ));
        assert_eq!(
            classify_dsl_safety(&DslCommand::ClickXY(10, 20), Some(&tbl)),
            SafetyVerdict::SafeFastPath
        );
        assert_eq!(
            classify_dsl_safety(&DslCommand::Point("Search".to_string()), Some(&tbl)),
            SafetyVerdict::SafeFastPath
        );
        assert!(matches!(
            classify_dsl_safety(&DslCommand::Point("Delete Account".to_string()), Some(&tbl)),
            SafetyVerdict::NeedsApproval { .. }
        ));
        assert!(matches!(
            classify_dsl_safety(
                &DslCommand::TypeElem {
                    id: 1,
                    text: "line1\nline2".to_string(),
                },
                Some(&tbl)
            ),
            SafetyVerdict::NeedsApproval { .. }
        ));
    }
}

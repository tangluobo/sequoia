//! Import text-based SecureCRT keymaps without evaluating file contents as code.
use super::decode_sequence;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

pub const MAX_FILE_BYTES: usize = 256 * 1024;
const MAX_ENTRIES: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keymap {
    pub name: String,
    pub bindings: Vec<Binding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Send(String),
    TerminalKey(String),
    Disable,
    Copy,
    Paste,
    ClearScreen,
    Scroll(i16),
    Local(LocalAction),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    #[default]
    Send,
    Script,
    Program,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalAction {
    pub kind: Kind,
    pub path: PathBuf,
    pub args: Vec<String>,
}

impl LocalAction {
    pub fn parse(kind: Kind, command: &str) -> Result<Self> {
        ensure!(command.len() <= 4096, "动作命令太长");
        let mut parts = words(command)?.into_iter();
        let path = parts.next().context("请填写脚本或可执行文件")?;
        let action = Self {
            kind,
            path: path.into(),
            args: parts.collect(),
        };
        action.validate()?;
        Ok(action)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.kind != Kind::Send
                && !self.path.as_os_str().is_empty()
                && self.path.as_os_str().len() <= 4096,
            "脚本或可执行文件路径无效"
        );
        ensure!(
            self.args.len() <= 64
                && self
                    .args
                    .iter()
                    .all(|arg| arg.len() <= 4096 && !arg.contains('\0')),
            "动作参数无效"
        );
        Ok(())
    }
}

fn words(command: &str) -> Result<Vec<String>> {
    let mut quote = false;
    let mut started = false;
    let mut word = String::new();
    let mut parts = Vec::new();
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                quote = !quote;
                started = true;
            }
            '\\' if quote && chars.peek() == Some(&'"') => {
                chars.next();
                word.push('"');
            }
            ';' if !quote => break,
            ch if ch.is_whitespace() && !quote => {
                if std::mem::take(&mut started) {
                    parts.push(std::mem::take(&mut word));
                }
            }
            ch => {
                word.push(ch);
                started = true;
            }
        }
    }
    ensure!(!quote, "动作命令中的引号没有闭合");
    if started {
        parts.push(word);
    }
    Ok(parts)
}

pub struct Imported {
    pub map: Keymap,
    pub skipped_lines: Vec<usize>,
}

impl Keymap {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.name.len() <= 255 && !self.name.chars().any(char::is_control),
            "键盘映射文件名无效"
        );
        ensure!(
            !self.bindings.is_empty() && self.bindings.len() <= MAX_ENTRIES,
            "键盘映射应包含 1–{MAX_ENTRIES} 条按键"
        );
        let mut seen = BTreeSet::new();
        for binding in &self.bindings {
            ensure!(known_key(&binding.key), "键盘映射包含不支持的按键");
            ensure!(
                seen.insert((&binding.key, binding.ctrl, binding.alt, binding.shift)),
                "键盘映射包含重复按键"
            );
            match &binding.action {
                Action::Send(sequence) => {
                    decode_sequence(sequence)?;
                }
                Action::TerminalKey(key) => ensure!(
                    super::MAPPABLE_KEYS.contains(&key.as_str()),
                    "终端映射按键无效"
                ),
                Action::Local(action) => action.validate()?,
                _ => {}
            }
        }
        Ok(())
    }
}

pub fn import(name: String, bytes: &[u8]) -> Result<Imported> {
    ensure!(bytes.len() <= MAX_FILE_BYTES, "键盘映射文件最大为 256 KiB");
    let text = decode_file(bytes)?;
    let mut bindings: Vec<Binding> = Vec::new();
    let mut skipped_lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        let number = index + 1;
        let Some(binding) = parse_line(line).with_context(|| format!("键盘映射第 {number} 行"))?
        else {
            if skipped_lines.len() < MAX_ENTRIES {
                skipped_lines.push(number);
            }
            continue;
        };
        let same = |previous: &Binding| {
            previous.key == binding.key
                && previous.ctrl == binding.ctrl
                && previous.alt == binding.alt
                && previous.shift == binding.shift
        };
        if let Some(index) = bindings.iter().position(same) {
            bindings[index] = binding;
        } else {
            ensure!(
                bindings.len() < MAX_ENTRIES,
                "键盘映射最多包含 {MAX_ENTRIES} 条按键"
            );
            bindings.push(binding);
        }
    }
    let map = Keymap {
        name,
        bindings,
        directory: None,
    };
    map.validate()?;
    Ok(Imported { map, skipped_lines })
}

fn decode_file(bytes: &[u8]) -> Result<String> {
    if let Some((body, little)) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .map(|body| (body, true))
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]).map(|body| (body, false)))
    {
        ensure!(body.len().is_multiple_of(2), "键盘映射的 UTF-16 文件不完整");
        let units: Vec<_> = body
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(|pair| {
                if little {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        return String::from_utf16(&units).context("键盘映射的 UTF-16 编码有误");
    }
    Ok(
        std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .context("键盘映射须使用 UTF-8 或带 BOM 的 UTF-16 编码")?
            .to_owned(),
    )
}

fn parse_line(line: &str) -> Result<Option<Binding>> {
    let mut tokens = line.split_whitespace();
    let mode = tokens.next().context("缺少修饰键")?;
    let source_key = tokens.next().context("缺少按键")?;
    let value = line[mode.len()..].trim_start()[source_key.len()..].trim_start();
    ensure!(!value.is_empty(), "缺少按键动作");
    if mode != "N" && !mode.bytes().all(|b| b"CASE".contains(&b)) {
        return Ok(None);
    }
    let Some(key) = virtual_key(source_key) else {
        return Ok(None);
    };
    let action = if let Some(quoted) = value.strip_prefix('"') {
        let mut escape = false;
        let end = quoted
            .char_indices()
            .find_map(|(index, ch)| {
                if std::mem::take(&mut escape) {
                    return None;
                }
                escape = ch == '\\';
                (ch == '"').then_some(index)
            })
            .context("发送内容缺少结尾引号")?;
        let trailing = quoted[end + 1..].trim_start();
        ensure!(
            trailing.is_empty() || trailing.starts_with(';'),
            "引号后有未知文本"
        );
        let sequence = &quoted[..end];
        if sequence.is_empty() {
            Action::Disable
        } else {
            decode_sequence(sequence)?;
            Action::Send(sequence.into())
        }
    } else {
        let end = value.find(char::is_whitespace).unwrap_or(value.len());
        let verb = &value[..end];
        let payload = value[end..].trim_start();
        let command = value.split(';').next().unwrap_or_default().trim();
        let terminal_key = |name: &str| Action::TerminalKey(name.to_owned());
        let local = match verb {
            "SCRIPT" | "RUN" | "RUN_SCRIPT" => Some(Kind::Script),
            "LAUNCH" | "LAUNCH_APP" | "LAUNCH_APPLICATION" | "LAUNCH_PROGRAM" | "RUN_PROGRAM" => {
                Some(Kind::Program)
            }
            _ => None,
        };
        if let Some(kind) = local {
            return Ok(Some(Binding {
                key,
                ctrl: mode.contains('C'),
                alt: mode.contains('A'),
                shift: mode.contains('S'),
                action: Action::Local(LocalAction::parse(kind, payload)?),
            }));
        }
        match command {
            "VT_CURSOR_UP" => terminal_key("Up"),
            "VT_CURSOR_DOWN" => terminal_key("Down"),
            "VT_CURSOR_LEFT" => terminal_key("Left"),
            "VT_CURSOR_RIGHT" => terminal_key("Right"),
            "VT_PF1" => terminal_key("F1"),
            "VT_PF2" => terminal_key("F2"),
            "VT_PF3" => terminal_key("F3"),
            "VT_PF4" => terminal_key("F4"),
            "DISABLE" | "NOOP" | "NONE" => Action::Disable,
            "MENU_COPY" => Action::Copy,
            "MENU_PASTE" => Action::Paste,
            "MENU_CLEAR_SCREEN" => Action::ClearScreen,
            "SB_LINE_UP" => Action::Scroll(1),
            "SB_LINE_DOWN" => Action::Scroll(-1),
            "SB_PAGE_UP" => Action::Scroll(24),
            "SB_PAGE_DOWN" => Action::Scroll(-24),
            "SB_HOME" => Action::Scroll(i16::MAX),
            "SB_END" => Action::Scroll(i16::MIN),
            _ => return Ok(None),
        }
    };
    Ok(Some(Binding {
        key,
        ctrl: mode.contains('C'),
        alt: mode.contains('A'),
        shift: mode.contains('S'),
        action,
    }))
}

fn virtual_key(key: &str) -> Option<String> {
    let key = match key.strip_prefix("VK_").unwrap_or(key) {
        "BACK" => "Backspace",
        "RETURN" => "Enter",
        "TAB" => "Tab",
        "ESCAPE" => "Escape",
        "LEFT" => "Left",
        "RIGHT" => "Right",
        "UP" => "Up",
        "DOWN" => "Down",
        "HOME" => "Home",
        "END" => "End",
        "PRIOR" => "PageUp",
        "NEXT" => "PageDown",
        "INSERT" => "Insert",
        "DELETE" => "Delete",
        "SPACE" => "Space",
        "0xBA" | "SEMICOLON" => "Semicolon",
        "0xBB" | "PLUS" | "EQUALS" => "Equals",
        "0xBC" | "COMMA" => "Comma",
        "0xBD" | "MINUS" => "Minus",
        "0xBE" | "PERIOD" => "Period",
        "0xBF" | "SLASH" => "Slash",
        "0xC0" | "BACKTICK" => "Backtick",
        "0xDB" | "OPENBRACKET" => "OpenBracket",
        "0xDC" | "BACKSLASH" => "Backslash",
        "0xDD" | "CLOSEBRACKET" => "CloseBracket",
        "0xDE" | "QUOTE" => "Quote",
        "QUESTION" => "Slash",
        "UNDERSCORE" => "Minus",
        "AT" => "2",
        "ASCIICIRCUM" => "6",
        other => other,
    };
    known_key(key).then(|| key.to_owned())
}

fn known_key(key: &str) -> bool {
    super::MAPPABLE_KEYS.contains(&key)
        || matches!(
            key,
            "Enter"
                | "Escape"
                | "Space"
                | "Colon"
                | "Semicolon"
                | "Comma"
                | "Minus"
                | "Period"
                | "Slash"
                | "Backtick"
                | "OpenBracket"
                | "CloseBracket"
                | "Backslash"
                | "Quote"
                | "Equals"
        )
        || matches!(key.as_bytes(), [b'A'..=b'Z' | b'0'..=b'9'])
        || key
            .strip_prefix('F')
            .and_then(|value| value.parse::<u8>().ok())
            .is_some_and(|value| (1..=35).contains(&value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_securecrt_modifiers_octal_and_named_actions_with_utf16_bom() -> Result<()> {
        let source = r#"; user mapping
N VK_F5 "\e[15~"
CS VK_BACK "\177"
C 0xBF "\037"
E VK_LEFT VT_CURSOR_LEFT
C VK_F11 RUN "local-script"
N VK_F6 ""
"#;
        let mut file = vec![0xff, 0xfe];
        file.extend(source.encode_utf16().flat_map(u16::to_le_bytes));
        let imported = import("fixture.key".into(), &file)?;
        assert!(imported.skipped_lines.is_empty());
        let bindings = imported.map.bindings;
        assert_eq!(bindings.len(), 6);
        assert!(bindings[1].ctrl && bindings[1].shift);
        assert_eq!(bindings[1].key, "Backspace");
        assert_eq!(bindings[2].key, "Slash");
        assert_eq!(bindings[3].action, Action::TerminalKey("Left".into()));
        assert!(
            matches!(&bindings[4].action, Action::Local(action) if action.kind == Kind::Script && action.path == std::path::Path::new("local-script"))
        );
        assert_eq!(bindings[5].action, Action::Disable);
        let Action::Send(sequence) = &bindings[1].action else {
            unreachable!()
        };
        assert_eq!(decode_sequence(sequence)?, [127]);
        Ok(())
    }
}

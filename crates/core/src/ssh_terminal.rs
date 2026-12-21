//! Persisted SSH terminal options and byte sequences, shared by UI and transport.
use crate::{Connection, preferences::Preferences};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

pub mod environment;
pub mod keymap;
pub mod logon;

pub const APPEARANCE_KEY: &str = "tomatoSshAppearance";
pub const OPTIONS_KEY: &str = "tomatoSshOptions";
pub const MAPPABLE_KEYS: &[&str] = &[
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Insert",
    "Delete",
    "Backspace",
    "Tab",
    "Up",
    "Down",
    "Left",
    "Right",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Palette {
    pub foreground: [u8; 3],
    pub background: [u8; 3],
    pub selection: [u8; 3],
    pub ansi: [[u8; 3]; 16],
}

pub const CLASSIC: Palette = Palette {
    foreground: [229, 229, 229],
    background: [30, 30, 30],
    selection: [65, 85, 115],
    ansi: [
        [0, 0, 0],
        [205, 0, 0],
        [0, 205, 0],
        [205, 205, 0],
        [0, 0, 238],
        [205, 0, 205],
        [0, 205, 205],
        [229, 229, 229],
        [127, 127, 127],
        [255, 0, 0],
        [0, 255, 0],
        [255, 255, 0],
        [92, 92, 255],
        [255, 0, 255],
        [0, 255, 255],
        [255, 255, 255],
    ],
};

impl Default for Palette {
    fn default() -> Self {
        CLASSIC
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Appearance {
    pub palette: Palette,
    pub ansi_colors: bool,
    pub cursor_shape: CursorShape,
    pub cursor_color: Option<[u8; 3]>,
    pub cursor_blink: bool,
}

pub const DEFAULT_APPEARANCE: Appearance = Appearance {
    palette: CLASSIC,
    ansi_colors: true,
    cursor_shape: CursorShape::Block,
    cursor_color: None,
    cursor_blink: true,
};

impl Default for Appearance {
    fn default() -> Self {
        DEFAULT_APPEARANCE
    }
}

impl Appearance {
    pub fn session_override(connection: &Connection) -> Option<Self> {
        serde_json::from_value(connection.options.get(APPEARANCE_KEY)?.clone()).ok()
    }
}

impl Preferences {
    pub fn ssh_appearance(&self) -> Appearance {
        self.extra
            .get(APPEARANCE_KEY)
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .unwrap_or_default()
    }

    pub fn set_ssh_appearance(&mut self, appearance: &Appearance) {
        self.extra
            .insert(APPEARANCE_KEY.into(), serde_json::json!(appearance));
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalType {
    #[default]
    #[serde(rename = "xterm-256color")]
    Xterm256,
    #[serde(rename = "xterm")]
    Xterm,
    #[serde(rename = "vt100")]
    Vt100,
    #[serde(rename = "vt102")]
    Vt102,
    #[serde(rename = "vt220")]
    Vt220,
    #[serde(rename = "vt320")]
    Vt320,
    #[serde(rename = "linux")]
    Linux,
    #[serde(rename = "ansi")]
    Ansi,
    #[serde(rename = "scoansi")]
    ScoAnsi,
    #[serde(rename = "wy50")]
    Wyse50,
    #[serde(rename = "wy60")]
    Wyse60,
    #[serde(rename = "tvi910")]
    Tvi910,
    #[serde(rename = "tvi925")]
    Tvi925,
}

impl TerminalType {
    pub const ALL: [Self; 13] = [
        Self::Xterm256,
        Self::Xterm,
        Self::Vt100,
        Self::Vt102,
        Self::Vt220,
        Self::Vt320,
        Self::Linux,
        Self::Ansi,
        Self::ScoAnsi,
        Self::Wyse50,
        Self::Wyse60,
        Self::Tvi910,
        Self::Tvi925,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Xterm256 => "xterm-256color",
            Self::Xterm => "xterm",
            Self::Vt100 => "vt100",
            Self::Vt102 => "vt102",
            Self::Vt220 => "vt220",
            Self::Vt320 => "vt320",
            Self::Linux => "linux",
            Self::Ansi => "ansi",
            Self::ScoAnsi => "scoansi",
            Self::Wyse50 => "wy50",
            Self::Wyse60 => "wy60",
            Self::Tvi910 => "tvi910",
            Self::Tvi925 => "tvi925",
        }
    }

    pub fn legacy(self) -> bool {
        matches!(
            self,
            Self::Wyse50 | Self::Wyse60 | Self::Tvi910 | Self::Tvi925
        )
    }

    /// Rows and columns for legacy conversational profiles with fixed addressing.
    pub fn fixed_size(self) -> Option<(u16, u16)> {
        self.legacy().then_some((24, 80))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AntiIdle {
    Off,
    Protocol {
        seconds: u32,
        max_missed: usize,
    },
    Text {
        seconds: u32,
        idle_only: bool,
        sequence: String,
    },
}

impl Default for AntiIdle {
    fn default() -> Self {
        Self::Protocol {
            seconds: 10,
            max_missed: 3,
        }
    }
}

impl AntiIdle {
    fn validate(&self) -> Result<()> {
        match self {
            Self::Off => Ok(()),
            Self::Protocol {
                seconds,
                max_missed,
            } => {
                ensure!((1..=3600).contains(seconds), "心跳间隔必须在 1–3600 秒之间");
                ensure!(
                    (1..=20).contains(max_missed),
                    "心跳未应答上限必须在 1–20 次之间"
                );
                Ok(())
            }
            Self::Text {
                seconds, sequence, ..
            } => {
                ensure!((1..=3600).contains(seconds), "发送间隔必须在 1–3600 秒之间");
                decode_sequence(sequence)?;
                Ok(())
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Backspace {
    #[default]
    ControlH,
    Delete,
}

impl Backspace {
    pub fn byte(self) -> u8 {
        match self {
            Self::ControlH => 8,
            Self::Delete => 127,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyMapping {
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub sequence: String,
    #[serde(default)]
    pub kind: keymap::Kind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PromptStyle {
    #[default]
    Bracketed,
    Remote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BashPrompt {
    Bracketed,
    Conventional(PromptAttributes),
}

pub struct BashStartup {
    pub prompt: BashPrompt,
    pub text: String,
    pub wrapped_rows: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PromptAttributes {
    pub username: TextAttributes,
    pub hostname: TextAttributes,
    pub directory: TextAttributes,
    pub suffix: TextAttributes,
    pub input: TextAttributes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextAttributes {
    pub foreground: AnsiColor,
    pub background: AnsiColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnsiColor {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub terminal_type: TerminalType,
    pub anti_idle: AntiIdle,
    pub backspace: Backspace,
    pub prompt_style: PromptStyle,
    pub highlight_bash_paste: bool,
    pub confirm_multiline_paste: bool,
    pub key_mappings: Vec<KeyMapping>,
    pub imported_keymap: Option<keymap::Keymap>,
    pub allow_local_key_actions: bool,
}

impl Options {
    pub fn from_connection(connection: &Connection) -> Self {
        connection
            .options
            .get(OPTIONS_KEY)
            .and_then(|value| serde_json::from_value::<Self>(value.clone()).ok())
            .filter(|value| value.validate().is_ok())
            .unwrap_or_default()
    }

    pub fn validate(&self) -> Result<()> {
        self.anti_idle.validate()?;
        if let Some(keymap) = &self.imported_keymap {
            keymap.validate()?;
        }
        ensure!(self.key_mappings.len() <= 32, "最多可配置 32 条按键映射");
        let mut keys = std::collections::BTreeSet::new();
        for mapping in &self.key_mappings {
            ensure!(
                MAPPABLE_KEYS.contains(&mapping.key.as_str()),
                "不支持映射此按键"
            );
            ensure!(
                keys.insert((&mapping.key, mapping.ctrl, mapping.alt, mapping.shift)),
                "按键映射重复"
            );
            if mapping.kind == keymap::Kind::Send {
                decode_sequence(&mapping.sequence)?;
            } else {
                keymap::LocalAction::parse(mapping.kind, &mapping.sequence)?;
            }
        }
        Ok(())
    }
}

/// Decode printable UTF-8 and conventional terminal escapes into channel bytes.
pub fn decode_sequence(text: &str) -> Result<Vec<u8>> {
    ensure!(
        !text.is_empty() && text.len() <= 4096,
        "发送内容必须为 1–4096 字节"
    );
    let mut encoded = Vec::with_capacity(text.len());
    let mut input = text.bytes().peekable();
    while let Some(byte) = input.next() {
        encoded.push(match byte {
            b'\\' => match input.next() {
                Some(b'\\') => b'\\',
                Some(b'"') => b'"',
                Some(b'r') => b'\r',
                Some(b'n') => b'\n',
                Some(b't') => b'\t',
                Some(b'b') => 8,
                Some(b'a') => 7,
                Some(b'f') => 12,
                Some(b'e') => 27,
                Some(first @ b'0'..=b'7') => {
                    let mut value = u16::from(first - b'0');
                    for _ in 0..2 {
                        let Some(next) = input.next_if(|byte| (b'0'..=b'7').contains(byte)) else {
                            break;
                        };
                        value = value * 8 + u16::from(next - b'0');
                    }
                    u8::try_from(value).context("八进制转义超出一个字节")?
                }
                Some(b'x') => {
                    let mut digits = input
                        .by_ref()
                        .take(2)
                        .map(|digit| char::from(digit).to_digit(16));
                    match (digits.next(), digits.next()) {
                        (Some(Some(high)), Some(Some(low))) => (high * 16 + low) as u8,
                        _ => bail!("十六进制转义需要两位数字"),
                    }
                }
                _ => bail!("发送内容含有不支持的转义序列"),
            },
            _ => byte,
        });
    }
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_ssh_options_default_to_brackets_and_unhighlighted_paste() -> Result<()> {
        let old: Options = serde_json::from_value(serde_json::json!({"terminalType":"xterm"}))?;
        assert_eq!(old.prompt_style, PromptStyle::Bracketed);
        assert!(!old.highlight_bash_paste);
        let changed = Options {
            prompt_style: PromptStyle::Remote,
            highlight_bash_paste: true,
            ..old
        };
        assert_eq!(
            serde_json::from_value::<Options>(serde_json::to_value(&changed)?)?,
            changed
        );
        Ok(())
    }

    #[test]
    fn terminal_sequences_preserve_literal_text_and_raw_control_bytes() {
        assert_eq!(
            decode_sequence(r"你好\e[3~\r\n\t\x00\xFF\\").unwrap(),
            b"\xe4\xbd\xa0\xe5\xa5\xbd\x1b[3~\r\n\t\0\xff\\"
        );
        for value in ["", r"\q", r"\xG0", r"\x1", "\\"] {
            assert!(decode_sequence(value).is_err());
        }
    }
}

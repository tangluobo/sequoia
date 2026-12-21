use crate::{Connection, catalog};
use anyhow::{Result, bail, ensure};

pub mod automation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyboard,
    Mouse,
    Automation,
}

impl Kind {
    pub fn from_tool(tool: &str) -> Option<Self> {
        if tool == catalog::KEYBOARD_SYNC.0 {
            Some(Self::Keyboard)
        } else if tool == catalog::MOUSE_SYNC.0 {
            Some(Self::Mouse)
        } else if tool == catalog::AUTO_KEYS.0 {
            Some(Self::Automation)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub title: String,
    pub role_title: String,
    pub hotkey: String,
    pub background: bool,
    pub left: bool,
    pub right: bool,
    pub automation: Option<Box<automation::Settings>>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            title: String::new(),
            role_title: String::new(),
            hotkey: String::new(),
            background: true,
            left: true,
            right: true,
            automation: None,
        }
    }
}

impl Profile {
    pub fn from_connection(connection: &Connection) -> Self {
        let option = |key| {
            connection
                .options
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true)
        };
        Self {
            title: connection.text("windowTitle").into(),
            role_title: connection.text("windowSyncRoleTitle").into(),
            hotkey: connection.text("windowSyncHotkey").into(),
            background: option("windowSyncBackground"),
            left: option("windowSyncLeft"),
            right: option("windowSyncRight"),
            automation: (connection.text("toolType") == catalog::AUTO_KEYS.0).then(|| {
                connection
                    .options
                    .get("windowSyncAutomation")
                    .cloned()
                    .and_then(|value| serde_json::from_value(value).ok())
                    .unwrap_or_default()
            }),
        }
    }

    pub fn save(&self, connection: &mut Connection) {
        connection.set("windowTitle", self.title.trim());
        if self.role_title.trim().is_empty() {
            connection.options.remove("windowSyncRoleTitle");
        } else {
            connection.set("windowSyncRoleTitle", self.role_title.trim());
        }
        connection.set("windowSyncHotkey", self.hotkey.trim());
        connection.set("windowSyncBackground", self.background);
        connection.set("windowSyncLeft", self.left);
        connection.set("windowSyncRight", self.right);
        if let Some(settings) = &self.automation {
            connection.set("windowSyncAutomation", serde_json::json!(settings));
        }
    }

    pub fn validate(&self, kind: Kind) -> Result<Option<Shortcut>> {
        ensure!(!self.title.trim().is_empty(), "请输入窗口名称");
        RoleTitle::parse_optional(&self.role_title)?;
        ensure!(
            kind != Kind::Mouse || self.left || self.right,
            "请选择至少一个鼠标按键"
        );
        Shortcut::parse_optional(self.hotkey.trim())
    }
}

/// An optional game title template with one literal `{角色}` placeholder.
pub struct RoleTitle {
    prefix: String,
    suffix: String,
}

impl RoleTitle {
    pub fn parse_optional(template: &str) -> Result<Option<Self>> {
        let template = template.trim();
        if template.is_empty() {
            return Ok(None);
        }
        let (prefix, suffix) = template.split_once("{角色}").ok_or_else(|| {
            anyhow::anyhow!("角色标题规则应包含一个 {{角色}}，例如 游戏 - {{角色}}")
        })?;
        ensure!(
            !suffix.contains("{角色}") && !(prefix.is_empty() && suffix.is_empty()),
            "角色标题规则需要一个固定前缀或后缀"
        );
        Ok(Some(Self {
            prefix: prefix.into(),
            suffix: suffix.into(),
        }))
    }

    pub fn identify<'a>(&self, title: &'a str) -> Option<&'a str> {
        let name = title
            .trim()
            .strip_prefix(&self.prefix)?
            .strip_suffix(&self.suffix)?
            .trim();
        (!name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control))
            .then_some(name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shortcut {
    pub key: u16,
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Shortcut {
    pub fn parse_optional(text: &str) -> Result<Option<Self>> {
        if text.is_empty() {
            return Ok(None);
        }
        Self::parse(text).map(Some)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut shortcut = Self::default();
        let mut parts = text.split('+').map(str::trim);
        let key = parts.next_back().unwrap_or_default();
        for part in parts {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" if !shortcut.control => shortcut.control = true,
                "shift" if !shortcut.shift => shortcut.shift = true,
                "alt" if !shortcut.alt => shortcut.alt = true,
                _ => bail!("快捷键格式无效，例如 Ctrl+F8"),
            }
        }
        shortcut.key = virtual_key(key)?;
        Ok(shortcut)
    }
}

pub fn virtual_key(key: &str) -> Result<u16> {
    let key = key.trim().to_ascii_uppercase();
    Ok(match key.as_str() {
        "ENTER" => 0x0d,
        "SPACE" => 0x20,
        "TAB" => 0x09,
        "ESC" | "ESCAPE" => 0x1b,
        "BACKSPACE" => 0x08,
        "LEFT" => 0x25,
        "UP" => 0x26,
        "RIGHT" => 0x27,
        "DOWN" => 0x28,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" => 0x21,
        "PAGEDOWN" => 0x22,
        "INSERT" => 0x2d,
        "DELETE" => 0x2e,
        "SHIFT" => 0x10,
        "CTRL" | "CONTROL" => 0x11,
        "ALT" => 0x12,
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => {
            u16::from(key.as_bytes()[0])
        }
        _ => match key
            .strip_prefix('F')
            .and_then(|number| number.parse::<u16>().ok())
        {
            Some(number @ 1..=24) => 0x6f + number,
            _ => bail!("按键无效，请使用字母、数字、F1–F24 或方向键等按键名称"),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_round_trip_and_hotkeys_are_typed() -> Result<()> {
        let mut connection = Connection::new("TOOL");
        connection.set("toolType", catalog::MOUSE_SYNC.0);
        connection.set("otherToolData", "legacy");
        let profile = Profile {
            title: "  示例窗口  ".into(),
            role_title: "示例窗口 - {角色}".into(),
            hotkey: "Ctrl+Shift+F8".into(),
            right: false,
            ..Default::default()
        };
        profile.save(&mut connection);
        let restored = Profile::from_connection(&connection);
        assert_eq!(restored.title, "示例窗口");
        let rule = RoleTitle::parse_optional(&restored.role_title)?.unwrap();
        assert_eq!(rule.identify("示例窗口 - 青云"), Some("青云"));
        assert_eq!(rule.identify("其他游戏 - 青云"), None);
        assert!(RoleTitle::parse_optional("{角色}-{角色}").is_err());
        assert!(restored.left && !restored.right);
        assert_eq!(
            restored.validate(Kind::Mouse)?,
            Some(Shortcut {
                key: 0x77,
                control: true,
                shift: true,
                alt: false
            })
        );
        assert_eq!(connection.text("otherToolData"), "legacy");
        assert!(Shortcut::parse("Ctrl+Ctrl+F8").is_err());
        Ok(())
    }
}

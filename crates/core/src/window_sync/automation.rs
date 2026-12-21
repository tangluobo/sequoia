use super::Shortcut;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const SLOT_COUNT: usize = 10;
pub const LEGACY_KEYS: [&str; 43] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "1", "2", "3", "4",
    "5", "6", "7", "8", "9", "0", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "A", "S", "D",
    "F", "G", "H", "J", "K", "L", "Space", "Tab",
];
pub const MIN_INTERVAL: Duration = Duration::from_millis(100);
pub const MAX_INTERVAL: Duration = Duration::from_secs(86400);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Role {
    pub game: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowTitle {
    pub game: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    #[default]
    Checked,
    Role(Role),
    Window(WindowTitle),
    LegacyIndex(usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    pub enabled: bool,
    pub key: String,
    pub seconds: String,
    #[serde(default)]
    pub target: Target,
}

impl Slot {
    pub fn action(&self) -> Result<(Shortcut, Duration)> {
        let key = Shortcut::parse(&self.key)?;
        let seconds: f64 = self
            .seconds
            .trim()
            .parse()
            .context("请输入有效的间隔秒数")?;
        ensure!(
            (MIN_INTERVAL.as_secs_f64()..=MAX_INTERVAL.as_secs_f64()).contains(&seconds),
            "间隔须在 0.1 到 86400 秒之间"
        );
        Ok((key, Duration::from_secs_f64(seconds)))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Slots,
    Roles,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleSlots {
    pub role: Role,
    pub slots: [bool; SLOT_COUNT],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alias {
    pub window: WindowTitle,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub mode: Mode,
    pub slots: [Slot; SLOT_COUNT],
    pub roles: Vec<RoleSlots>,
    pub aliases: Vec<Alias>,
}

impl Settings {
    pub fn slots_for(&self, role: &Role) -> [bool; SLOT_COUNT] {
        self.roles
            .iter()
            .find(|row| &row.role == role)
            .map(|row| row.slots)
            .unwrap_or_default()
    }

    pub fn set_role_slots(&mut self, role: Role, slots: [bool; SLOT_COUNT]) {
        self.roles.retain(|row| row.role != role);
        if slots.iter().any(|checked| *checked) {
            self.roles.push(RoleSlots { role, slots });
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Slots,
            slots: std::array::from_fn(|index| Slot {
                enabled: false,
                key: LEGACY_KEYS[index].into(),
                seconds: "5.0".into(),
                target: Target::Checked,
            }),
            roles: Vec::new(),
            aliases: Vec::new(),
        }
    }
}

pub fn import_legacy(bytes: &[u8]) -> Result<(Settings, bool)> {
    let text = if let Some((raw, little)) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .map(|raw| (raw, true))
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]).map(|raw| (raw, false)))
    {
        ensure!(raw.len().is_multiple_of(2), "旧方案的 Unicode 内容不完整");
        let codes: Vec<_> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&code| {
                if little {
                    u16::from_le_bytes(code)
                } else {
                    u16::from_be_bytes(code)
                }
            })
            .collect();
        String::from_utf16(&codes).context("旧方案的 Unicode 内容无效")?
    } else {
        // Legacy settings used the system code page. Its action fields contain only ASCII.
        String::from_utf8_lossy(bytes).into_owned()
    };
    let mut settings = Settings::default();
    let mut background = true;
    let mut found = false;
    let mut section = "";
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(header) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            section = header;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if section.eq_ignore_ascii_case("General") && key.eq_ignore_ascii_case("BackgroundEnabled")
        {
            background = value != "0";
        }
        let Some(index) = section
            .get(..6)
            .filter(|prefix| prefix.eq_ignore_ascii_case("Action"))
            .and_then(|_| section.get(6..)?.parse::<usize>().ok())
            .and_then(|index| index.checked_sub(1))
        else {
            continue;
        };
        let Some(slot) = settings.slots.get_mut(index) else {
            continue;
        };
        if key.eq_ignore_ascii_case("Enabled") {
            slot.enabled = value != "0";
        } else if key.eq_ignore_ascii_case("KeyIndex") {
            let index = value.parse::<usize>().context("旧方案的按键序号无效")?;
            slot.key = LEGACY_KEYS
                .get(index)
                .context("旧方案的按键序号超出范围")?
                .to_string();
        } else if key.eq_ignore_ascii_case("IntervalSeconds") {
            slot.seconds = value.into();
        } else if key.eq_ignore_ascii_case("TargetIndex") {
            let index = value.parse::<i32>().context("旧方案的窗口序号无效")?;
            slot.target = if index > 0 {
                Target::LegacyIndex(index as usize)
            } else {
                Target::Checked
            };
        } else {
            continue;
        }
        found = true;
    }
    ensure!(found, "该文件中没有自动按键槽位");
    Ok((settings, background))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_legacy_slots_without_assuming_window_order() -> Result<()> {
        let input = "[General]\r\nBackgroundEnabled=0\r\n[Action2]\r\nEnabled=1\r\nKeyIndex=41\r\nIntervalSeconds=0.25\r\nTargetIndex=3\r\n";
        let utf16: Vec<_> = [0xff, 0xfe]
            .into_iter()
            .chain(input.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let (imported, background) = import_legacy(&utf16)?;
        assert!(!background);
        assert!(!imported.slots[0].enabled);
        assert!(imported.slots[1].enabled);
        assert_eq!(imported.slots[1].key, "Space");
        assert_eq!(imported.slots[1].target, Target::LegacyIndex(3));
        assert_eq!(imported.slots[1].action()?.1, Duration::from_millis(250));
        assert!(import_legacy(b"[Other]\nEnabled=1").is_err());
        Ok(())
    }

    #[test]
    fn connection_restores_independent_role_choices_for_each_game() {
        use crate::{Connection, catalog, window_sync::Profile};
        let mut connection = Connection::new("TOOL");
        connection.set("toolType", catalog::AUTO_KEYS.0);
        connection.set("legacyOption", "preserve");
        let first = Role {
            game: "寻仙".into(),
            name: "青岚".into(),
        };
        let second = Role {
            game: "其他游戏".into(),
            name: first.name.clone(),
        };
        let mut first_slots = [false; SLOT_COUNT];
        first_slots[0] = true;
        let mut second_slots = [false; SLOT_COUNT];
        second_slots[4] = true;
        let mut settings = Settings {
            mode: Mode::Roles,
            ..Default::default()
        };
        settings.set_role_slots(first.clone(), first_slots);
        settings.set_role_slots(second.clone(), second_slots);
        Profile {
            title: "游戏".into(),
            automation: Some(Box::new(settings)),
            ..Default::default()
        }
        .save(&mut connection);
        let restored = Profile::from_connection(&connection).automation.unwrap();
        assert_eq!(restored.mode, Mode::Roles);
        assert_eq!(restored.slots_for(&first), first_slots);
        assert_eq!(restored.slots_for(&second), second_slots);
        assert_eq!(connection.text("legacyOption"), "preserve");
    }
}

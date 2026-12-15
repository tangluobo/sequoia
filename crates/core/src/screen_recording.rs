use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

pub const FILE_NAME: &str = "screen-recording.json";
pub const MIN_BITRATE: u32 = 250;
pub const MAX_BITRATE: u32 = 80_000;
pub const MAX_FPS: u32 = 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Original,
    P720,
    #[default]
    P1080,
    P1440,
    P2160,
}

impl Resolution {
    pub fn dimensions(self) -> Option<(u32, u32)> {
        match self {
            Self::Original => None,
            Self::P720 => Some((1280, 720)),
            Self::P1080 => Some((1920, 1080)),
            Self::P1440 => Some((2560, 1440)),
            Self::P2160 => Some((3840, 2160)),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub directory: PathBuf,
    pub resolution: Resolution,
    pub bitrate_kbps: u32,
    pub fps: u32,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        let directory = directories::UserDirs::new()
            .map(|dirs| {
                dirs.video_dir()
                    .map_or_else(|| dirs.home_dir().join("Videos"), Into::into)
            })
            .unwrap_or_else(|| PathBuf::from("Videos"));
        Self {
            directory,
            resolution: Resolution::default(),
            bitrate_kbps: 6_000,
            fps: 30,
            extra: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.directory.as_os_str().is_empty(), "请选择录制保存目录");
        ensure!(
            (MIN_BITRATE..=MAX_BITRATE).contains(&self.bitrate_kbps),
            "码率须在 {MIN_BITRATE}～{MAX_BITRATE} kbps 之间"
        );
        ensure!(
            (1..=MAX_FPS).contains(&self.fps),
            "帧率须在 1～{MAX_FPS} FPS 之间"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Target {
    PrimaryDisplay,
    Display(String),
    Window(String),
    SystemPicker,
}

use crate::backup::Control;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const IMAGE_EXTENSIONS: &[&str] = &["iso", "img", "dd", "raw", "bin"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    WindowsUefi,
    Raw,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub number: u32,
    pub path: String,
    pub unique_id: String,
    pub serial: String,
    pub name: String,
    pub size: u64,
    pub sector_size: u32,
    pub letters: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub disk: Disk,
    pub image: PathBuf,
    pub mode: Mode,
    pub verify: bool,
}

#[cfg(windows)]
mod windows;

pub fn disks() -> Result<Vec<Disk>> {
    #[cfg(windows)]
    return windows::disks();
    #[cfg(not(windows))]
    anyhow::bail!("启动盘制作目前支持 Windows")
}

pub fn write(request: Request, control: &Control) -> Result<String> {
    #[cfg(windows)]
    return windows::write(request, control);
    #[cfg(not(windows))]
    {
        let _ = (request, control);
        anyhow::bail!("启动盘制作目前支持 Windows");
    }
}

pub fn worker_entry() -> Option<i32> {
    #[cfg(windows)]
    return windows::worker_entry();
    #[cfg(not(windows))]
    None
}

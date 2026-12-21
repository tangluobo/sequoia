use super::*;
use anyhow::{Context, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Component, Path, Prefix},
};

mod elevation;
mod install;
mod raw;
mod storage;

pub(super) use elevation::worker_entry;

pub(super) fn disks() -> Result<Vec<Disk>> {
    storage::disks()
}

pub(super) fn write(mut request: Request, control: &Control) -> Result<String> {
    request.image = image_file(&request.image)?;
    control.check()?;
    if tomato_native_usb::is_elevated()? {
        write_local(&request, control)
    } else {
        elevation::write(request, control)
    }
}

fn write_local(request: &Request, control: &Control) -> Result<String> {
    ensure!(tomato_native_usb::is_elevated()?, "刻录需要管理员权限");
    let image = image_file(&request.image)?;
    control.reset(0);
    control.log("正在检查镜像与目标 U 盘…");
    storage::preflight(&request.disk, &image)?;
    let key = format!("{:x}", Sha256::digest(request.disk.path.as_bytes()));
    let _lease = tomato_native_usb::DiskLease::acquire(&key)?;
    match request.mode {
        Mode::WindowsUefi => install::write(&request.disk, &image, control),
        Mode::Raw => raw::write(&request.disk, &image, request.verify, control),
    }
}

fn image_file(path: &Path) -> Result<PathBuf> {
    fn local(path: &Path) -> bool {
        path.is_absolute()
            && matches!(path.components().next(), Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    }
    ensure!(local(path), "请选择本地系统镜像文件");
    let path = fs::canonicalize(path).context("找不到系统镜像")?;
    ensure!(local(&path) && path.is_file(), "请选择本地系统镜像文件");
    ensure!(
        path.extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| IMAGE_EXTENSIONS
                .iter()
                .any(|extension| extension.eq_ignore_ascii_case(value))),
        "系统镜像类型不受支持"
    );
    let text = path.to_str().context("镜像路径包含无法识别的字符")?;
    Ok(PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text)))
}

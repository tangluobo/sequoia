use super::{Settings, Snapshot};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

const MAX_BYTES: usize = 64 * 1024;

pub(super) fn load(path: &Path) -> Result<Snapshot> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Snapshot {
                settings: Settings::default(),
                revision: None,
            });
        }
        Err(error) => return Err(error).context("无法读取录制设置"),
    };
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_BYTES, "录制设置超过 64 KiB");
    let settings = serde_json::from_slice(&bytes).context("录制设置格式无效")?;
    Ok(Snapshot {
        settings,
        revision: Some(digest(&bytes)),
    })
}

pub(super) fn save(path: &Path, settings: Settings, revision: Option<&str>) -> Result<Snapshot> {
    settings.validate()?;
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut lock_path = path.as_os_str().to_os_string();
    lock_path.push(".lock");
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.try_lock().context("录制设置正由另一个进程保存")?;
    ensure!(
        load(path)?.revision.as_deref() == revision,
        "录制设置已被修改，请重新打开工具后再保存"
    );
    let bytes = serde_json::to_vec_pretty(&settings)?;
    ensure!(bytes.len() <= MAX_BYTES, "录制设置超过 64 KiB");
    tomato_core::config::atomic_write(path, &bytes)?;
    Ok(Snapshot {
        settings,
        revision: Some(digest(&bytes)),
    })
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

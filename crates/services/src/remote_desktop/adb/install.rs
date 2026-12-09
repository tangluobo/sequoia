use super::native::Transport;
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::Path,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{
    io::{self, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, BufReader},
    sync::Mutex,
    time::timeout,
};
use tokio_util::sync::{CancellationToken, DropGuard};

const CHUNK: usize = 64 * 1024;
const MAX_REPLY: u64 = 8 * 1024;

/// A job can only install on the transport active when it was requested.
#[derive(Clone, Debug)]
pub struct AdbInstaller(Weak<Device>);

pub(super) struct Device {
    transport: Transport,
    closed: CancellationToken,
    installation: Mutex<()>,
}

impl Device {
    pub(super) fn attach(transport: Transport) -> (Arc<Self>, DropGuard) {
        let closed = CancellationToken::new();
        let lifetime = closed.clone().drop_guard();
        let device = Arc::new(Self {
            transport,
            closed,
            installation: Mutex::new(()),
        });
        (device, lifetime)
    }

    pub(super) fn handle(self: &Arc<Self>) -> AdbInstaller {
        AdbInstaller(Arc::downgrade(self))
    }
}

impl AdbInstaller {
    pub(crate) async fn install(&self, path: &Path) -> Result<()> {
        let device = self.0.upgrade().context("ADB 连接已断开")?;
        let _permit = device
            .installation
            .try_lock()
            .map_err(|_| anyhow::anyhow!("此设备正在安装 APK，请稍后再试"))?;
        tokio::select! {
            biased;
            _ = device.closed.cancelled() => bail!("ADB 连接已断开，安装任务已结束"),
            result = timeout(Duration::from_secs(15 * 60), install(&device.transport, path)) => {
                result.context("ADB 安装超时，请检查设备上的安装状态")?
            }
        }
    }
}

async fn install(transport: &Transport, path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("apk")),
        "请选择 .apk 文件"
    );
    ensure!(
        tokio::fs::metadata(path)
            .await
            .context("无法读取 APK")?
            .is_file(),
        "请选择普通 APK 文件"
    );
    let file = tokio::fs::File::open(path).await.context("无法打开 APK")?;
    let size = file.metadata().await.context("无法读取 APK 大小")?.len();
    ensure!(size > 0, "APK 文件为空");

    // Only the byte count goes into the device command. The local file name stays local.
    let stream = transport
        .open_upload(&format!("exec:cmd package install -r -S {size}"))
        .await
        .context("无法打开 Android 安装通道")?;
    transfer(stream, file, size).await
}

async fn transfer(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    source: impl AsyncRead + Unpin,
    size: u64,
) -> Result<()> {
    let (reader, mut writer) = io::split(stream);
    let response = read_response(reader);
    let upload = async {
        let mut source = BufReader::with_capacity(CHUNK, source.take(size));
        let sent = io::copy_buf(&mut source, &mut writer)
            .await
            .context("上传 APK 失败")?;
        ensure!(sent == size, "APK 在上传期间变短，安装已中止");
        Ok(())
    };
    tokio::pin!(response, upload);
    // The package manager can reject an install before consuming its stdin. Read its
    // reply during upload, and leave the write side open until the result comes back.
    tokio::select! {
        biased;
        result = &mut response => {
            result?;
            upload.await
        }
        result = &mut upload => {
            result?;
            timeout(Duration::from_secs(180), response)
                .await.context("等待 Android 安装结果超时，请检查设备上的安装状态")?
        }
    }
}

async fn read_response(reader: impl AsyncRead + Unpin) -> Result<()> {
    let mut reader = BufReader::new(reader.take(MAX_REPLY + 1));
    let mut line = Vec::new();
    let mut received = 0;
    let mut diagnostic = None;
    loop {
        line.clear();
        let count = reader
            .read_until(b'\n', &mut line)
            .await
            .context("读取 Android 安装结果失败")? as u64;
        if count == 0 {
            break;
        }
        received += count;
        ensure!(received <= MAX_REPLY, "Android 安装结果过长");
        let text = String::from_utf8_lossy(&line);
        let text = text.trim();
        if text == "Success" {
            return Ok(());
        }
        if text.starts_with("Failure") || text.starts_with("Error:") {
            bail!(
                "Android 安装失败：{}",
                text.chars().take(512).collect::<String>()
            );
        }
        if !text.is_empty() && diagnostic.is_none() {
            diagnostic = Some(text.chars().take(512).collect::<String>());
        }
    }
    let reason = diagnostic.context("Android 未返回安装结果，请检查设备上的安装状态")?;
    bail!("Android 安装失败：{reason}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn shows_device_refusal_even_when_it_does_not_read_the_apk() -> Result<()> {
        let (stream, mut device) = io::duplex(64);
        device
            .write_all(b"Failure [INSTALL_FAILED_USER_RESTRICTED]\n")
            .await?;
        let file = io::repeat(0);
        let result = timeout(Duration::from_secs(1), transfer(stream, file, 4096)).await?;
        let error = result.unwrap_err().to_string();
        assert!(error.contains("INSTALL_FAILED_USER_RESTRICTED"), "{error}");
        Ok(())
    }
}

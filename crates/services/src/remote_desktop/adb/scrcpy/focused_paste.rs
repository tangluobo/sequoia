//! Send a paste action to the focused Android editor without injecting a key event.
use super::{Cleanup, native};
use anyhow::{Context, Result, bail, ensure};
use std::time::Duration;
use tokio::{io::AsyncReadExt, time::timeout};

const HELPER: &[u8] = include_bytes!("../../../../assets/adb/tomato-focused-paste.jar");
const TEST: &str = "org.tomato.adbpaste.FocusedPaste#testPaste";

pub(super) async fn perform(transport: &native::Transport) -> Result<bool> {
    let path = format!(
        "/data/local/tmp/tomato-focused-paste-{}.jar",
        uuid::Uuid::new_v4().simple()
    );
    let _cleanup = Cleanup::new(transport, path.clone());
    if transport.push(&path, HELPER).await.is_err() {
        return Ok(false);
    }
    let mut response = String::new();
    timeout(Duration::from_secs(10), async {
        transport
            .open(&format!("exec:uiautomator runtest {path} -c {TEST} -s"))
            .await?
            .take(4097)
            .read_to_string(&mut response)
            .await?;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("等待 Android 输入框完成粘贴超时")??;
    ensure!(response.len() <= 4096, "Android 输入框粘贴响应过长");
    for line in response.lines() {
        match line.trim().trim_start_matches('.') {
            "TOMATO_FOCUSED_PASTE_OK" => return Ok(true),
            "TOMATO_FOCUSED_PASTE_UNAVAILABLE" => return Ok(false),
            _ => {}
        }
    }
    if response.contains("uiautomator: not found")
        || response.contains("uiautomator: inaccessible or not found")
    {
        return Ok(false);
    }
    bail!("Android 未确认输入框粘贴，请检查当前输入框内容")
}

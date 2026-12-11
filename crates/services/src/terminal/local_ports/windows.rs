use super::*;
use anyhow::anyhow;
use serde::Deserialize;
use std::{os::windows::process::CommandExt, path::PathBuf, process::Command};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const LIST: &str = r#"
$owners = @{}
function New-Listener($protocol, $entry) {
    $id = $entry.OwningProcess
    if (!$owners.ContainsKey($id)) {
        $name = ''
        $started = $null
        $process = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($null -ne $process) {
            try {
                $name = [string]$process.ProcessName
                $started = $process.StartTime.ToFileTimeUtc().ToString()
            } catch {} finally { $process.Dispose() }
        }
        $owners[$id] = @($name, $started)
    }
    [pscustomobject]@{
        protocol = $protocol
        address = $entry.LocalAddress
        port = $entry.LocalPort
        pid = $id
        name = $owners[$id][0]
        started = $owners[$id][1]
    }
}
$rows = @(
    Get-NetTCPConnection | Where-Object State -eq Listen | ForEach-Object { New-Listener tcp $_ }
    Get-NetUDPEndpoint | ForEach-Object { New-Listener udp $_ }
)
ConvertTo-Json -InputObject $rows -Compress
"#;

#[derive(Deserialize)]
struct Row {
    protocol: String,
    address: String,
    port: u16,
    pid: u32,
    name: String,
    started: Option<String>,
}

pub(super) fn list() -> Result<Vec<Listener>> {
    let rows: Vec<Row> =
        serde_json::from_slice(&powershell(LIST)?).context("读取 Windows 端口列表")?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let address = if row.address.contains(':') {
                format!("[{}]:{}", row.address, row.port)
            } else {
                format!("{}:{}", row.address, row.port)
            };
            Some(Listener {
                protocol: match row.protocol.as_str() {
                    "tcp" => Protocol::Tcp,
                    "udp" => Protocol::Udp,
                    _ => return None,
                },
                address: address.parse().ok()?,
                owner: (row.pid != 0).then_some(Owner {
                    pid: row.pid,
                    name: row.name,
                    started: row.started,
                }),
            })
        })
        .collect())
}

pub(super) fn signal(owner: &Owner) -> Result<()> {
    let started = owner
        .started
        .as_deref()
        .and_then(|time| time.parse::<u64>().ok())
        .ok_or_else(|| anyhow!("无法核实进程身份"))?;
    // Keep the .NET process handle open between checking its start time and terminating it.
    powershell(&format!(
        r#"
$process = Get-Process -Id {}
try {{
    $null = $process.Handle
    if ($process.StartTime.ToFileTimeUtc() -ne {}) {{ exit 3 }}
    $process.Kill()
}} finally {{ $process.Dispose() }}
"#,
        owner.pid, started
    ))?;
    Ok(())
}

fn powershell(script: &str) -> Result<Vec<u8>> {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let output = Command::new(root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "$ErrorActionPreference = 'Stop'; [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); {script}"
        ))
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .context("启动 Windows PowerShell 失败")?;
    match output.status.code() {
        Some(0) => Ok(output.stdout),
        Some(3) => anyhow::bail!("进程已变化，请刷新后重试"),
        _ => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let message = stderr.lines().find(|line| !line.trim().is_empty());
            anyhow::bail!(
                "Windows 端口操作失败（{}）",
                message.unwrap_or("系统命令未返回详情")
            );
        }
    }
}

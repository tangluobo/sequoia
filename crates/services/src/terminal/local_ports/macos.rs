use super::*;
use anyhow::{anyhow, ensure};
use rustix::process::{Pid, Signal, kill_process};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    process::Command,
};

pub(super) fn list() -> Result<Vec<Listener>> {
    let starts = process_times(None)?;
    let mut listeners = Vec::new();
    for (protocol, selector) in [(Protocol::Tcp, "-iTCP"), (Protocol::Udp, "-iUDP")] {
        let mut command = Command::new("/usr/sbin/lsof");
        command.args(["-nP", "-w", selector, "-F0pcftn"]);
        if protocol == Protocol::Tcp {
            command.arg("-sTCP:LISTEN");
        }
        let output = command.output().context("启动 macOS lsof 失败")?;
        // lsof uses status 1 with no output when the selection matches no sockets.
        ensure!(
            output.status.success()
                || output.status.code() == Some(1)
                    && output.stdout.is_empty()
                    && output.stderr.is_empty(),
            "读取 macOS 端口列表失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        parse(&output.stdout, protocol, &starts, &mut listeners);
    }
    Ok(listeners)
}

fn parse(
    contents: &[u8],
    protocol: Protocol,
    starts: &BTreeMap<u32, String>,
    rows: &mut Vec<Listener>,
) {
    let mut pid = None;
    let mut name = String::new();
    let mut family = "";
    let contents = String::from_utf8_lossy(contents);
    for field in contents.split('\0').map(|s| s.trim_start_matches('\n')) {
        let (Some(&kind), Some(value)) = (field.as_bytes().first(), field.get(1..)) else {
            continue;
        };
        match kind {
            b'p' => {
                pid = value.parse().ok();
                name.clear();
                family = "";
            }
            b'c' => name = value.into(),
            b'f' => family = "",
            b't' => family = value,
            b'n' => {
                if let Some(pid) = pid
                    && let Some(address) = parse_address(value, family)
                {
                    rows.push(Listener {
                        protocol,
                        address,
                        owner: Some(Owner {
                            pid,
                            name: name.clone(),
                            started: starts.get(&pid).cloned(),
                        }),
                    });
                }
            }
            _ => {}
        }
    }
}

fn parse_address(value: &str, family: &str) -> Option<SocketAddr> {
    if value.contains("->") {
        return None;
    }
    let (host, port) = value.rsplit_once(':')?;
    let port = port.parse().ok()?;
    let ip = match (host, family) {
        ("*", "IPv4") => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        ("*", "IPv6") => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        _ => host
            .trim_matches(['[', ']'])
            .split('%')
            .next()?
            .parse()
            .ok()?,
    };
    (port != 0).then(|| SocketAddr::new(ip, port))
}

fn process_times(pid: Option<u32>) -> Result<BTreeMap<u32, String>> {
    let mut command = Command::new("/bin/ps");
    command.env("LC_ALL", "C").env("TZ", "UTC0");
    if let Some(pid) = pid {
        command.arg("-p").arg(pid.to_string());
    } else {
        command.arg("-A");
    }
    let output = command
        .args(["-o", "pid=", "-o", "lstart="])
        .output()
        .context("启动 macOS ps 失败")?;
    ensure!(output.status.success(), "进程已退出或无法读取");
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, started) = line.trim().split_once(char::is_whitespace)?;
            Some((pid.parse().ok()?, started.trim().into()))
        })
        .collect())
}

pub(super) fn signal(owner: &Owner) -> Result<()> {
    let pid = i32::try_from(owner.pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| anyhow!("无效进程 PID"))?;
    ensure!(
        process_times(Some(owner.pid))?
            .get(&owner.pid)
            .is_some_and(|time| Some(time) == owner.started.as_ref()),
        "进程已变化，请刷新后重试"
    );
    kill_process(pid, Signal::KILL).context("发送停止信号失败")
}

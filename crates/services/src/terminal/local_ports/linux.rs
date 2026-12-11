use super::*;
use anyhow::{anyhow, ensure};
use rustix::process::{Pid, PidfdFlags, Signal, kill_process, pidfd_open, pidfd_send_signal};
use std::{
    fs,
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
};

pub(super) fn list() -> Result<Vec<Listener>> {
    let mut sockets = BTreeMap::new();
    for (protocol, file) in [(Protocol::Tcp, "tcp"), (Protocol::Udp, "udp")] {
        let path = format!("/proc/net/{file}");
        read_table(
            &fs::read_to_string(&path).with_context(|| path.clone())?,
            protocol,
            false,
            &mut sockets,
        );
        let path = format!("{path}6");
        match fs::read_to_string(&path) {
            Ok(contents) => read_table(&contents, protocol, true, &mut sockets),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).context(path),
        }
    }
    if sockets.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = BTreeSet::new();
    let mut listeners = Vec::new();
    for entry in fs::read_dir("/proc").context("读取 /proc")?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        let path = entry.path();
        let Ok(fds) = fs::read_dir(path.join("fd")) else {
            continue;
        };
        let mut owned = BTreeSet::new();
        for fd in fds.flatten() {
            if let Ok(link) = fs::read_link(fd.path())
                && let Some(inode) = link.to_str().and_then(socket_inode)
                && sockets.contains_key(&inode)
            {
                owned.insert(inode);
            }
        }
        if owned.is_empty() {
            continue;
        }
        let Some((name, started)) = process_info(&path) else {
            continue;
        };
        for inode in owned {
            let (protocol, address) = sockets[&inode];
            seen.insert(inode);
            listeners.push(Listener {
                protocol,
                address,
                owner: Some(Owner {
                    pid,
                    name: name.clone(),
                    started: Some(started.clone()),
                }),
            });
        }
    }
    listeners.extend(
        sockets
            .into_iter()
            .filter_map(|(inode, (protocol, address))| {
                (!seen.contains(&inode)).then_some(Listener {
                    protocol,
                    address,
                    owner: None,
                })
            }),
    );
    Ok(listeners)
}

fn read_table(
    contents: &str,
    protocol: Protocol,
    ipv6: bool,
    sockets: &mut BTreeMap<u64, (Protocol, SocketAddr)>,
) {
    for line in contents.lines().skip(1) {
        let mut fields = line.split_whitespace().skip(1);
        if let (Some(local), Some(_), Some(state), Some(inode)) =
            (fields.next(), fields.next(), fields.next(), fields.nth(5))
            && state
                == match protocol {
                    Protocol::Tcp => "0A",
                    Protocol::Udp => "07",
                }
            && let Ok(inode) = inode.parse()
            && inode != 0
            && let Some(address) = decode_address(local, ipv6)
            && address.port() != 0
        {
            sockets.insert(inode, (protocol, address));
        }
    }
}

fn decode_address(value: &str, ipv6: bool) -> Option<SocketAddr> {
    let (hex, port) = value.rsplit_once(':')?;
    let ip = if ipv6 {
        if hex.len() != 32 || !hex.is_ascii() {
            return None;
        }
        let mut octets = [0; 16];
        for start in (0..16).step_by(4) {
            let word = u32::from_str_radix(&hex[start * 2..start * 2 + 8], 16).ok()?;
            octets[start..start + 4].copy_from_slice(&word.to_ne_bytes());
        }
        IpAddr::V6(Ipv6Addr::from(octets))
    } else {
        let word = u32::from_str_radix(hex, 16).ok()?;
        IpAddr::V4(Ipv4Addr::from(word.to_ne_bytes()))
    };
    Some(SocketAddr::new(ip, u16::from_str_radix(port, 16).ok()?))
}

fn socket_inode(target: &str) -> Option<u64> {
    target
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

fn process_info(path: &Path) -> Option<(String, String)> {
    let stat = fs::read(path.join("stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    let (_, stat) = stat.split_once('(')?;
    let (name, fields) = stat.rsplit_once(')')?;
    let started = fields.split_whitespace().nth(19)?;
    Some((name.into(), started.into()))
}

pub(super) fn signal(owner: &Owner) -> Result<()> {
    let pid = i32::try_from(owner.pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| anyhow!("无效进程 PID"))?;
    let handle = match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(fd) => Some(fd),
        Err(rustix::io::Errno::NOSYS) => None,
        Err(error) => return Err(error).context("打开进程失败"),
    };
    let (_, started) = process_info(Path::new(&format!("/proc/{}", owner.pid)))
        .ok_or_else(|| anyhow!("进程已退出或无法读取"))?;
    ensure!(Some(started) == owner.started, "进程已变化，请刷新后重试");
    match handle {
        Some(fd) => pidfd_send_signal(fd, Signal::KILL),
        None => kill_process(pid, Signal::KILL),
    }
    .context("发送停止信号失败")
}

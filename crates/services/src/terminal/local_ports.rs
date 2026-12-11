//! Local listener discovery and process control. Callers run these operations off the UI thread.
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
};

use anyhow::{Context, Result};

#[cfg(target_os = "linux")]
#[path = "local_ports/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "local_ports/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "local_ports/windows.rs"]
mod platform;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use super::*;
    pub(super) fn list() -> Result<Vec<Listener>> {
        anyhow::bail!("当前平台不支持本地端口查询")
    }
    pub(super) fn signal(_: &Owner) -> Result<()> {
        anyhow::bail!("当前平台不支持本地进程停止")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Owner {
    pub pid: u32,
    pub name: String,
    started: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Listener {
    pub protocol: Protocol,
    pub address: SocketAddr,
    pub owner: Option<Owner>,
}

impl Listener {
    pub fn stop_target(&self) -> Option<StopTarget> {
        let owner = self.owner.as_ref()?;
        let last_system_pid = if cfg!(windows) { 4 } else { 1 };
        (owner.started.is_some() && owner.pid > last_system_pid && owner.pid != std::process::id())
            .then(|| StopTarget {
                protocol: self.protocol,
                address: self.address,
                owner: owner.clone(),
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StopTarget {
    protocol: Protocol,
    address: SocketAddr,
    owner: Owner,
}

impl StopTarget {
    pub fn owner(&self) -> &Owner {
        &self.owner
    }
}

pub fn list() -> Result<Vec<Listener>> {
    let mut listeners = platform::list()?;
    listeners.sort_unstable_by(|a, b| {
        (a.protocol, a.address.port(), a.address, &a.owner).cmp(&(
            b.protocol,
            b.address.port(),
            b.address,
            &b.owner,
        ))
    });
    listeners.dedup();
    Ok(listeners)
}

pub struct StopReport {
    pub requested: usize,
    pub errors: Vec<String>,
}

pub fn stop(targets: &[StopTarget]) -> Result<StopReport> {
    let current: BTreeSet<_> = list()?.iter().filter_map(Listener::stop_target).collect();
    let mut by_pid = BTreeMap::<_, Vec<_>>::new();
    for target in targets {
        by_pid.entry(target.owner.pid).or_default().push(target);
    }
    let mut report = StopReport {
        requested: 0,
        errors: Vec::new(),
    };
    for (pid, group) in by_pid {
        let result = group
            .iter()
            .find(|target| current.contains(target))
            .context("端口归属已变化，请刷新后重试")
            .and_then(|target| platform::signal(&target.owner));
        match result {
            Ok(()) => report.requested += 1,
            Err(error) => report.errors.push(format!("PID {pid}：{error:#}")),
        }
    }
    Ok(report)
}

#[cfg(all(test, any(windows, target_os = "linux", target_os = "macos")))]
#[path = "local_ports/tests.rs"]
mod tests;

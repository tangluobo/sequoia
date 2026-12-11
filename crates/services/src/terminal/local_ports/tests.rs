use super::*;
use anyhow::ensure;
use std::{
    fs,
    net::{TcpListener, UdpSocket},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const FIXTURE: &str = "TOMATO_TEST_LOCAL_PORT_FIXTURE";

#[test]
fn listener_process_fixture() -> Result<()> {
    let Some(path) = std::env::var_os(FIXTURE) else {
        return Ok(());
    };
    let tcp = TcpListener::bind("127.0.0.1:0")?;
    let udp = UdpSocket::bind("127.0.0.1:0")?;
    let ipv6 = TcpListener::bind("[::1]:0").ok();
    let mut ports = format!("tcp {}\nudp {}\n", tcp.local_addr()?, udp.local_addr()?);
    if let Some(ipv6) = &ipv6 {
        use std::fmt::Write as _;
        writeln!(ports, "tcp {}", ipv6.local_addr()?)?;
    }
    let path = std::path::PathBuf::from(path);
    let staging = path.with_extension("tmp");
    fs::write(&staging, ports)?;
    fs::rename(staging, path)?;
    thread::sleep(Duration::from_secs(60));
    Ok(())
}

struct Fixture(Child);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn lists_loopback_listeners_and_stops_only_the_current_owner() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let ports = dir.path().join("ports");
    let mut child = Fixture(
        Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "terminal::local_ports::tests::listener_process_fixture",
            ])
            .env(FIXTURE, &ports)
            .stdout(Stdio::null())
            .spawn()?,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let endpoints = loop {
        if let Ok(contents) = fs::read_to_string(&ports) {
            break contents;
        }
        ensure!(
            child.0.try_wait()?.is_none() && Instant::now() < deadline,
            "回环端口夹具未启动"
        );
        thread::sleep(Duration::from_millis(20));
    };
    let listeners = list()?;
    let targets = endpoints
        .lines()
        .map(|line| -> Result<_> {
            let (protocol, address) = line.split_once(' ').expect("fixture endpoint");
            let address = address.parse::<SocketAddr>()?;
            Ok(listeners
                .iter()
                .find(|row| {
                    row.protocol.label() == protocol
                        && row.address == address
                        && row
                            .owner
                            .as_ref()
                            .is_some_and(|owner| owner.pid == child.0.id())
                })
                .and_then(Listener::stop_target)
                .expect("fixture listener with verified owner"))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut stale = targets[0].clone();
    stale.owner.started = Some("0".into());
    let mut closed = targets[0].clone();
    closed.address.set_port(0);
    let stale = stop(&[stale, closed])?;
    assert_eq!(stale.requested, 0);
    assert_eq!(stale.errors.len(), 1);
    assert!(child.0.try_wait()?.is_none());

    let stopped = stop(&targets)?;
    assert_eq!(stopped.requested, 1, "{:?}", stopped.errors);
    assert!(stopped.errors.is_empty());
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.0.try_wait()?.is_none() {
        ensure!(Instant::now() < deadline, "回环端口夹具未退出");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!list()?.iter().any(|row| {
        targets.iter().any(|target| {
            row.protocol == target.protocol
                && row.address == target.address
                && row
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.pid == target.owner.pid)
        })
    }));
    Ok(())
}

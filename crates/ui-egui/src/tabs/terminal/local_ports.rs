use std::{
    collections::BTreeSet,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
};

use tomato_services::terminal::{
    local_ports::{self, Listener, StopReport, StopTarget},
    ssh::tools::{Section, Table},
};

pub(crate) struct State {
    pub shown: bool,
    pub ratio: f32,
    pub tcp: bool,
    pub udp: bool,
    pub selected: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub widths: Option<Box<[f32]>>,
    pub snapshot: Option<Snapshot>,
    pub confirm: Vec<StopTarget>,
    pending: Option<Receiver<Update>>,
    pub notice: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            shown: false,
            ratio: 0.6,
            tcp: true,
            udp: false,
            selected: BTreeSet::new(),
            anchor: None,
            widths: None,
            snapshot: None,
            confirm: Vec::new(),
            pending: None,
            notice: None,
        }
    }
}

pub(crate) struct Snapshot {
    pub table: Table,
    pub targets: Vec<Option<StopTarget>>,
}

impl Snapshot {
    fn new(rows: Vec<Listener>) -> Self {
        let targets = rows.iter().map(Listener::stop_target).collect();
        let table = Table {
            section: Section::Ports,
            columns: ["协议", "本地地址", "端口", "PID", "进程"]
                .map(str::to_owned)
                .into(),
            rows: rows
                .into_iter()
                .map(|row| {
                    let (pid, name) = row.owner.map_or_else(
                        || ("—".into(), "未知".into()),
                        |owner| {
                            (
                                owner.pid.to_string(),
                                if owner.name.is_empty() {
                                    "未知".into()
                                } else {
                                    owner.name
                                },
                            )
                        },
                    );
                    vec![
                        row.protocol.label().into(),
                        match row.address {
                            std::net::SocketAddr::V4(addr) => addr.ip().to_string(),
                            std::net::SocketAddr::V6(addr) if addr.scope_id() != 0 => {
                                format!("{}%{}", addr.ip(), addr.scope_id())
                            }
                            std::net::SocketAddr::V6(addr) => addr.ip().to_string(),
                        },
                        row.address.port().to_string(),
                        pid,
                        name,
                    ]
                })
                .collect(),
            detail: String::new(),
        };
        Self { table, targets }
    }
}

struct Update {
    listeners: anyhow::Result<Vec<Listener>>,
    stopped: Option<anyhow::Result<StopReport>>,
}

impl State {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    pub fn run(&mut self, ctx: &egui::Context, targets: Vec<StopTarget>) {
        if self.busy() {
            return;
        }
        let (send, receive) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        let viewport = ctx.viewport_id();
        let reading = targets.is_empty();
        match thread::Builder::new()
            .name("tomato-local-ports".into())
            .spawn(move || {
                let stopped = (!reading).then(|| local_ports::stop(&targets));
                if stopped
                    .as_ref()
                    .is_some_and(|result| result.as_ref().is_ok_and(|report| report.requested > 0))
                {
                    // Let the operating system release sockets before reading the table again.
                    thread::sleep(Duration::from_millis(250));
                }
                let _ = send.send(Update {
                    listeners: local_ports::list(),
                    stopped,
                });
                ctx.request_repaint_of(viewport);
            }) {
            Ok(_) => {
                self.pending = Some(receive);
                self.notice = Some(
                    if reading {
                        "正在读取…"
                    } else {
                        "正在停止…"
                    }
                    .into(),
                );
            }
            Err(error) => self.notice = Some(format!("无法启动端口任务：{error}")),
        }
    }

    pub fn poll(&mut self) {
        let Some(pending) = &self.pending else { return };
        let update = match pending.try_recv() {
            Ok(update) => update,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                self.notice = Some("端口任务意外结束".into());
                return;
            }
        };
        self.pending = None;
        self.clear_selection();
        let mut notice = update.stopped.map(|result| match result {
            Ok(report) if report.errors.is_empty() => {
                format!("已请求停止 {} 个进程", report.requested)
            }
            Ok(report) => format!(
                "已请求停止 {} 个，失败 {} 个\n{}",
                report.requested,
                report.errors.len(),
                report.errors.join("\n")
            ),
            Err(error) => format!("停止失败：{error:#}"),
        });
        match update.listeners {
            Ok(rows) => self.snapshot = Some(Snapshot::new(rows)),
            Err(error) => {
                self.snapshot = None;
                let error = format!("读取失败：{error:#}");
                notice = Some(
                    notice.map_or_else(|| error.clone(), |notice| format!("{notice}\n{error}")),
                );
            }
        }
        self.notice = notice;
    }
}

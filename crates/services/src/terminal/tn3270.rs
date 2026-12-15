//! Native TN3270 transport. The presentation space is projected through the
//! shared terminal display without running an external emulator.
mod ebcdic;
mod screen;
#[cfg(test)]
mod tests;
mod wire;

use super::Status;
use anyhow::{Context, Result, ensure};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
};
use tomato_core::Connection;

pub const SIZE: (u16, u16) = (24, 80);
type Notifier = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

pub(super) struct Session {
    input: mpsc::Sender<Vec<u8>>,
    output: mpsc::Receiver<Vec<u8>>,
    status: Arc<Mutex<Status>>,
    notifier: Notifier,
    task: tokio::task::JoinHandle<()>,
}

impl Session {
    pub(super) fn start(connection: &Connection, runtime: &tokio::runtime::Handle) -> Result<Self> {
        let host = connection.text("host").trim().to_owned();
        let port = u16::try_from(connection.number("port"))?;
        ensure!(!host.is_empty() && port > 0, "TN3270 需要主机和有效的端口");
        let (input, receiver) = mpsc::channel(32);
        let (sender, output) = mpsc::channel(8);
        let status = Arc::new(Mutex::new(Status::Connecting));
        let state = Arc::clone(&status);
        let notifier: Notifier = Arc::new(Mutex::new(None));
        let notify = Arc::clone(&notifier);
        let task = runtime.spawn(async move {
            let result = async {
                let socket = tokio::time::timeout(
                    Duration::from_secs(15),
                    TcpStream::connect((host.as_str(), port)),
                )
                .await
                .context("TN3270 连接超时")??;
                socket.set_nodelay(true)?;
                run(socket, receiver, sender, &state, &notify).await
            }
            .await;
            set_status(
                &state,
                &notify,
                match result {
                    Ok(()) => Status::Exited,
                    Err(error) => Status::Failed(format!("{error:#}")),
                },
            );
        });
        Ok(Self {
            input,
            output,
            status,
            notifier,
            task,
        })
    }

    pub(super) fn on_output(&self, callback: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut notifier) = self.notifier.lock() {
            *notifier = Some(Arc::new(callback));
        }
        wake(&self.notifier);
    }

    pub(super) fn status(&self) -> Status {
        self.status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_else(|_| Status::Failed("TN3270 状态不可用".into()))
    }

    pub(super) fn try_read(&mut self) -> Option<Vec<u8>> {
        self.output.try_recv().ok()
    }

    pub(super) fn write(&self, bytes: &[u8]) -> Result<()> {
        ensure!(self.status() == Status::Ready, "TN3270 协商尚未完成");
        ensure!(bytes.len() <= 1024 * 1024, "单次终端输入最多 1 MiB");
        self.input
            .try_send(bytes.to_vec())
            .map_err(|_| anyhow::anyhow!("TN3270 输入队列已满或连接已关闭"))
    }

    pub(super) async fn stop(&mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn run(
    mut socket: TcpStream,
    mut input: mpsc::Receiver<Vec<u8>>,
    output: mpsc::Sender<Vec<u8>>,
    status: &Mutex<Status>,
    notifier: &Notifier,
) -> Result<()> {
    let mut wire = wire::Wire::default();
    let mut screen = screen::Screen::default();
    let mut buffer = [0u8; 8192];
    let negotiation = tokio::time::sleep(Duration::from_secs(20));
    tokio::pin!(negotiation);
    let mut ready = false;
    loop {
        let mut outbound = Vec::new();
        let redraw = tokio::select! {
            _ = &mut negotiation, if !ready => anyhow::bail!("TN3270 协议协商超时"),
            received = socket.read(&mut buffer) => {
                let count = received?;
                if count == 0 { break; }
                let mut records = Vec::new();
                wire.feed(&buffer[..count], &mut outbound, &mut records)?;
                if !ready && wire.ready() {
                    ready = true;
                    set_status(status, notifier, Status::Ready);
                }
                let redraw = !records.is_empty();
                for record in records {
                    if let Some(reply) = screen.record(&record)? { wire.frame(&reply, &mut outbound); }
                }
                redraw
            }
            bytes = input.recv() => {
                let Some(bytes) = bytes else { break };
                if let Some(reply) = screen.input(&bytes) { wire.frame(&reply, &mut outbound); }
                true
            }
        };
        if !outbound.is_empty() {
            socket.write_all(&outbound).await?;
        }
        if redraw {
            if output.send(screen.display()).await.is_err() {
                break;
            }
            wake(notifier);
        }
    }
    Ok(())
}

fn set_status(target: &Mutex<Status>, notifier: &Notifier, status: Status) {
    if let Ok(mut target) = target.lock() {
        *target = status;
    }
    wake(notifier);
}

fn wake(notifier: &Notifier) {
    if let Some(callback) = notifier.lock().ok().and_then(|entry| entry.clone()) {
        callback();
    }
}

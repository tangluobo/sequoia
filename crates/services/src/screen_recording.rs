//! Local screen capture and MP4 recording, shared by the desktop and CLI.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;

pub use tomato_core::screen_recording::{Settings, Target};
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod capture;
mod repository;
#[cfg(all(test, any(windows, target_os = "macos", target_os = "linux")))]
mod tests;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod video;

static RECORDER: Semaphore = Semaphore::const_new(1);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Request {
    Load {
        path: PathBuf,
    },
    Save {
        path: PathBuf,
        settings: Settings,
        revision: Option<String>,
    },
    Sources,
    Record {
        target: Target,
        settings: Settings,
        duration_seconds: Option<u32>,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Reply {
    Settings(Snapshot),
    Sources(Sources),
    Saved(Recording),
    Cancelled,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub settings: Settings,
    pub revision: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Source {
    pub target: Target,
    pub label: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Sources {
    pub system_picker: bool,
    pub displays: Vec<Source>,
    pub windows: Vec<Source>,
}

#[derive(Debug, Serialize)]
pub struct Recording {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub warning: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Recording(RecordingClock),
    Finalizing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordingClock {
    started: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
    resumed_at: Option<Instant>,
}

impl RecordingClock {
    fn new(started: Instant) -> Self {
        Self {
            started,
            paused_at: None,
            paused_total: Duration::ZERO,
            resumed_at: None,
        }
    }

    pub fn paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn elapsed(&self) -> Duration {
        self.elapsed_at(Instant::now())
    }

    fn elapsed_at(&self, now: Instant) -> Duration {
        self.paused_at
            .unwrap_or(now)
            .saturating_duration_since(self.started)
            .saturating_sub(self.paused_total)
    }

    fn toggle_pause(&mut self, now: Instant) {
        if let Some(paused) = self.paused_at.take() {
            self.paused_total += now.saturating_duration_since(paused);
            self.resumed_at = Some(now);
        } else {
            self.paused_at = Some(now);
        }
    }

    fn video_timestamp(&self, source_elapsed: Duration) -> Option<Duration> {
        if self.paused()
            || self.resumed_at.is_some_and(|resume| {
                source_elapsed < resume.saturating_duration_since(self.started)
            })
        {
            return None;
        }
        Some(source_elapsed.saturating_sub(self.paused_total))
    }
}

#[derive(Clone)]
pub struct Control {
    stop: CancellationToken,
    phase: watch::Sender<Phase>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl fmt::Debug for Control {
    fn fmt(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt.debug_struct("Control")
            .field("phase", &self.phase())
            .finish_non_exhaustive()
    }
}

impl Control {
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            stop: CancellationToken::new(),
            phase: watch::Sender::new(Phase::Preparing),
            notify: Arc::new(notify),
        }
    }

    pub fn stop(&self) {
        self.stop.cancel();
        (self.notify)();
    }

    pub fn stopping(&self) -> bool {
        self.stop.is_cancelled()
    }

    pub fn phase(&self) -> Phase {
        *self.phase.borrow()
    }

    pub fn toggle_pause(&self) {
        if self.phase.send_if_modified(|phase| {
            let Phase::Recording(clock) = phase else {
                return false;
            };
            if self.stopping() {
                return false;
            }
            clock.toggle_pause(Instant::now());
            true
        }) {
            (self.notify)();
        }
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    fn begin_recording(&self, started: Instant) {
        self.phase
            .send_replace(Phase::Recording(RecordingClock::new(started)));
        (self.notify)();
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    fn finalize(&self) -> Duration {
        let mut elapsed = Duration::ZERO;
        self.phase.send_modify(|phase| {
            if let Phase::Recording(clock) = phase {
                elapsed = clock.elapsed();
            }
            *phase = Phase::Finalizing;
        });
        (self.notify)();
        elapsed
    }
}

pub async fn wait_for_idle() {
    let _permit = RECORDER.acquire().await;
}

pub fn open_output_directory(directory: &Path) -> Result<()> {
    let directory = prepare_output_directory(directory)?;
    open::that_detached(directory).context("无法打开录制保存目录")
}

fn prepare_output_directory(directory: &Path) -> Result<PathBuf> {
    ensure!(!directory.as_os_str().is_empty(), "请选择录制保存目录");
    std::fs::create_dir_all(directory).context("无法创建录制保存目录")?;
    std::path::absolute(directory).context("无法解析录制保存目录")
}

pub async fn execute(request: Request, control: Option<Control>) -> Result<Reply> {
    let _stop_on_drop = control
        .as_ref()
        .map(|control| control.stop.clone().drop_guard());
    let permit = if let Request::Record {
        settings,
        duration_seconds,
        ..
    } = &request
    {
        settings.validate()?;
        ensure!(
            duration_seconds.is_none_or(|seconds| seconds > 0),
            "录制时长须大于零"
        );
        ensure!(
            control.is_some() || duration_seconds.is_some(),
            "命令行录制需要 duration_seconds"
        );
        Some(
            RECORDER
                .try_acquire()
                .context("已有录制正在进行或保存，请稍候")?,
        )
    } else {
        None
    };
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        match request {
            Request::Load { path } => Ok(Reply::Settings(repository::load(&path)?)),
            Request::Save {
                path,
                settings,
                revision,
            } => Ok(Reply::Settings(repository::save(
                &path,
                settings,
                revision.as_deref(),
            )?)),
            Request::Sources => Ok(Reply::Sources(capture::sources()?)),
            Request::Record {
                settings,
                target,
                duration_seconds,
            } => capture::record(
                &settings,
                &target,
                duration_seconds.map(|seconds| Duration::from_secs(u64::from(seconds))),
                &control.unwrap_or_else(|| Control::new(|| {})),
            ),
        }
    })
    .await?
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod capture {
    use super::*;
    pub(super) fn sources() -> Result<Sources> {
        anyhow::bail!("当前平台不支持屏幕录制")
    }
    pub(super) fn record(
        _: &Settings,
        _: &Target,
        _: Option<Duration>,
        _: &Control,
    ) -> Result<Reply> {
        anyhow::bail!("当前平台不支持屏幕录制")
    }
}

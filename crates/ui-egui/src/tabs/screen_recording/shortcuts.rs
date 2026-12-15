use egui::ViewportId;
use std::sync::{Arc, LazyLock, Mutex, Weak};
use tokio::sync::mpsc;

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod native;
#[cfg(target_os = "linux")]
mod portal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Start,
    Pause,
    Stop,
}

pub(super) const KEYS: [(Action, &str, u8); 3] = [
    (Action::Start, "开始录制", 9),
    (Action::Pause, "暂停／继续", 10),
    (Action::Stop, "停止并保存", 11),
];

pub(super) static DEFAULT_LABELS: LazyLock<[String; 3]> =
    LazyLock::new(|| KEYS.map(|(_, label, number)| format!("{label} Ctrl+Shift+F{number}")));

pub(super) enum Event {
    Action(Action),
    Ready([String; 3]),
    #[cfg(target_os = "linux")]
    Failed(String),
}

struct Dispatch {
    output: mpsc::Sender<Event>,
    ctx: egui::Context,
}

impl Dispatch {
    fn send(&self, event: Event) {
        if self.output.try_send(event).is_ok() {
            self.ctx.request_repaint_of(ViewportId::ROOT);
        }
    }
}

static OWNER: Mutex<Weak<Dispatch>> = Mutex::new(Weak::new());

pub(super) struct Registration {
    pub(super) events: mpsc::Receiver<Event>,
    _dispatch: Arc<Dispatch>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    _native: Option<native::Registration>,
    #[cfg(target_os = "linux")]
    _portal: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Registration {
    pub(super) fn open(
        ctx: &egui::Context,
        _runtime: &tokio::runtime::Handle,
    ) -> anyhow::Result<Self> {
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        anyhow::bail!("当前平台不支持全局快捷键");

        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let (output, events) = mpsc::channel(16);
            let dispatch = Arc::new(Dispatch {
                output,
                ctx: ctx.clone(),
            });
            {
                let mut owner = OWNER
                    .lock()
                    .map_err(|_| anyhow::anyhow!("全局快捷键无法初始化"))?;
                anyhow::ensure!(owner.upgrade().is_none(), "全局快捷键已在另一录制标签启用");
                *owner = Arc::downgrade(&dispatch);
            }
            #[cfg(target_os = "linux")]
            if portal::wayland() {
                let close = portal::start(_runtime, Arc::downgrade(&dispatch));
                return Ok(Self {
                    events,
                    _dispatch: dispatch,
                    _native: None,
                    _portal: Some(close),
                });
            }
            let native = native::Registration::open()?;
            dispatch.send(Event::Ready(DEFAULT_LABELS.clone()));
            Ok(Self {
                events,
                _dispatch: dispatch,
                _native: Some(native),
                #[cfg(target_os = "linux")]
                _portal: None,
            })
        }
    }
}

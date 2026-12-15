use std::path::PathBuf;
use tokio::sync::oneshot;
use tomato_services::screen_recording::{
    Control, Recording, Reply, Request, Snapshot, Sources, Target,
};

mod shortcuts;
pub(crate) use shortcuts::Action as ShortcutAction;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Display,
    Window,
}

pub struct State {
    pub(crate) path: PathBuf,
    runtime: Option<tokio::runtime::Handle>,
    pub(crate) requested_settings: bool,
    pub(crate) requested_sources: bool,
    pub(crate) snapshot: Option<Snapshot>,
    pub(crate) directory: String,
    pub(crate) directory_editor: super::text_state::Editor,
    pub(crate) sources: Option<Sources>,
    pub(crate) mode: Mode,
    pub(crate) display: Target,
    pub(crate) window: Option<Target>,
    pub(crate) control: Option<Control>,
    pub(crate) recording: Option<Recording>,
    pub(crate) notice: Option<&'static str>,
    pub(crate) directory_error: Option<String>,
    folder: Option<oneshot::Receiver<Option<PathBuf>>>,
    opening_directory: Option<(PathBuf, oneshot::Receiver<anyhow::Result<()>>)>,
    shortcuts: Option<shortcuts::Registration>,
    shortcut_keys: Option<[String; 3]>,
    pub(crate) shortcut_error: Option<String>,
}

impl State {
    pub(crate) fn new(path: PathBuf, runtime: Option<tokio::runtime::Handle>) -> Self {
        Self {
            path,
            runtime,
            requested_settings: false,
            requested_sources: false,
            snapshot: None,
            directory: String::new(),
            directory_editor: super::text_state::Editor::default(),
            sources: None,
            mode: Mode::Display,
            display: Target::PrimaryDisplay,
            window: None,
            control: None,
            recording: None,
            notice: None,
            directory_error: None,
            folder: None,
            opening_directory: None,
            shortcuts: None,
            shortcut_keys: None,
            shortcut_error: None,
        }
    }

    pub(crate) fn accept(&mut self, reply: Reply) {
        match reply {
            Reply::Settings(snapshot) => {
                self.notice = self.snapshot.is_some().then_some("设置已保存");
                self.directory = snapshot.settings.directory.to_string_lossy().into_owned();
                self.directory_editor.reset();
                self.snapshot = Some(snapshot);
            }
            Reply::Sources(sources) => {
                if !sources
                    .displays
                    .iter()
                    .any(|source| source.target == self.display)
                {
                    self.display = Target::PrimaryDisplay;
                }
                if self.window.as_ref().is_some_and(|target| {
                    !sources
                        .windows
                        .iter()
                        .any(|source| &source.target == target)
                }) {
                    self.window = None;
                }
                self.sources = Some(sources);
            }
            Reply::Saved(recording) => {
                self.control = None;
                self.notice = None;
                self.recording = Some(recording);
            }
            Reply::Cancelled => {
                self.control = None;
                self.notice = Some("录制已取消");
            }
        }
    }

    pub(crate) fn target(&self) -> Option<Target> {
        let sources = self.sources.as_ref()?;
        if sources.system_picker {
            return Some(Target::SystemPicker);
        }
        match self.mode {
            Mode::Display if !sources.displays.is_empty() => Some(self.display.clone()),
            Mode::Window => self.window.clone(),
            _ => None,
        }
    }

    pub(crate) fn start(&mut self, ctx: &egui::Context) -> Option<(Request, Control)> {
        if self.control.is_some() {
            return None;
        }
        let settings = self.snapshot.as_ref()?.settings.clone();
        settings.validate().ok()?;
        let target = self.target()?;
        let ctx = ctx.clone();
        let control = Control::new(move || ctx.request_repaint_of(egui::ViewportId::ROOT));
        self.control = Some(control.clone());
        self.notice = None;
        Some((
            Request::Record {
                target,
                settings,
                duration_seconds: None,
            },
            control,
        ))
    }

    pub(crate) fn has_shortcuts(&self) -> bool {
        self.shortcuts.is_some()
    }

    pub(crate) fn shortcut_labels(&self) -> [&str; 3] {
        let labels = self
            .shortcut_keys
            .as_ref()
            .unwrap_or(&shortcuts::DEFAULT_LABELS);
        std::array::from_fn(|index| labels[index].as_str())
    }

    pub(crate) fn shortcuts_pending(&self) -> bool {
        self.has_shortcuts() && self.shortcut_keys.is_none()
    }

    pub(crate) fn enable_shortcuts(&mut self, ctx: &egui::Context, enabled: bool) {
        self.shortcut_error = None;
        self.shortcut_keys = None;
        if !enabled {
            self.shortcuts = None;
        } else if let Some(runtime) = &self.runtime {
            match shortcuts::Registration::open(ctx, runtime) {
                Ok(shortcuts) => self.shortcuts = Some(shortcuts),
                Err(error) => self.shortcut_error = Some(format!("{error:#}")),
            }
        }
    }

    pub(crate) fn next_shortcut(&mut self) -> Option<ShortcutAction> {
        loop {
            match self.shortcuts.as_mut()?.events.try_recv().ok()? {
                shortcuts::Event::Action(action) => return Some(action),
                shortcuts::Event::Ready(keys) => self.shortcut_keys = Some(keys),
                #[cfg(target_os = "linux")]
                shortcuts::Event::Failed(error) => {
                    self.shortcut_error = Some(error);
                    self.shortcut_keys = None;
                    self.shortcuts = None;
                    return None;
                }
            }
        }
    }

    pub(crate) fn can_choose_directory(&self) -> bool {
        self.runtime.is_some() && self.folder.is_none()
    }

    pub(crate) fn choose_directory(&mut self, ctx: &egui::Context) {
        let Some(runtime) = &self.runtime else { return };
        let (sender, receiver) = oneshot::channel();
        let directory = self.directory.clone();
        let ctx = ctx.clone();
        runtime.spawn(async move {
            let folder = rfd::AsyncFileDialog::new()
                .set_title("选择录制保存目录")
                .set_directory(directory)
                .pick_folder()
                .await
                .map(|folder| folder.path().to_owned());
            let _ = sender.send(folder);
            ctx.request_repaint();
        });
        self.folder = Some(receiver);
    }

    pub(crate) fn can_open_directory(&self) -> bool {
        self.runtime.is_some()
            && self.opening_directory.is_none()
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| !snapshot.settings.directory.as_os_str().is_empty())
    }

    pub(crate) fn open_directory(&mut self, ctx: &egui::Context) {
        if !self.can_open_directory() {
            return;
        }
        let Some((runtime, snapshot)) = self.runtime.as_ref().zip(self.snapshot.as_ref()) else {
            return;
        };
        let directory = snapshot.settings.directory.clone();
        let target = directory.clone();
        let (sender, receiver) = oneshot::channel();
        let ctx = ctx.clone();
        self.directory_error = None;
        self.opening_directory = Some((directory, receiver));
        runtime.spawn_blocking(move || {
            let _ = sender.send(tomato_services::screen_recording::open_output_directory(
                &target,
            ));
            ctx.request_repaint();
        });
    }

    pub(crate) fn poll_directories(&mut self) {
        self.poll_directory_picker();
        if let Some((path, result)) = &mut self.opening_directory {
            let error = match result.try_recv() {
                Ok(result) => result.err().map(|error| format!("{error:#}")),
                Err(oneshot::error::TryRecvError::Closed) => Some("无法打开录制保存目录".into()),
                Err(oneshot::error::TryRecvError::Empty) => return,
            };
            if self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.settings.directory == *path)
            {
                self.directory_error = error;
            }
            self.opening_directory = None;
        }
    }

    fn poll_directory_picker(&mut self) {
        let Some(folder) = &mut self.folder else {
            return;
        };
        match folder.try_recv() {
            Ok(path) => {
                self.folder = None;
                if let Some(path) = path
                    && let Some(snapshot) = &mut self.snapshot
                {
                    self.directory = path.to_string_lossy().into_owned();
                    self.directory_editor.reset();
                    snapshot.settings.directory = path;
                    self.notice = None;
                    self.directory_error = None;
                }
            }
            Err(oneshot::error::TryRecvError::Closed) => self.folder = None,
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(control) = &self.control {
            control.stop();
        }
    }
}

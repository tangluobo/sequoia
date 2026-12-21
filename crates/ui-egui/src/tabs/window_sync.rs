use tomato_core::{
    Connection,
    window_sync::{Kind, Profile},
};
#[cfg(windows)]
mod automation;
#[cfg(windows)]
pub(crate) use automation::title_of;

pub(crate) struct State {
    pub(crate) kind: Kind,
    pub(crate) profile: Profile,
    pub(crate) saved: bool,
    pub(crate) connection_id: Option<String>,
    pub(crate) status: String,
    pub(crate) error: bool,
    #[cfg(windows)]
    pub(crate) desktop: Desktop,
}

impl State {
    pub(crate) fn new(kind: Kind) -> Self {
        Self {
            kind,
            profile: Profile {
                automation: (kind == Kind::Automation).then(Default::default),
                ..Default::default()
            },
            saved: false,
            connection_id: None,
            status: String::new(),
            error: false,
            #[cfg(windows)]
            desktop: Desktop::default(),
        }
    }

    pub(crate) fn load(&mut self, connection: &Connection) {
        *self = Self::new(self.kind);
        self.profile = Profile::from_connection(connection);
        self.saved = true;
        self.connection_id = Some(connection.id.clone());
    }
}

#[cfg(windows)]
mod windows_desktop {
    use super::*;
    use tomato_services::window_sync::{Command, Event, Session, Window};

    #[derive(Default)]
    pub(crate) struct Desktop {
        session: Option<Session>,
        pub(crate) windows: Vec<Window>,
        pub(crate) targets: Vec<bool>,
        pub(crate) source: usize,
        pub(crate) send_to: usize,
        pub(crate) key: String,
        pub(crate) running: bool,
        pub(crate) searching: bool,
        pub(crate) keyboard_source: Option<Window>,
        pub(crate) forwarded: u64,
        pub(crate) automation: super::automation::DesktopAutomation,
    }

    impl State {
        pub(crate) fn activate(&mut self, ctx: &egui::Context) {
            if self.desktop.session.is_some() {
                return;
            }
            let ctx = ctx.clone();
            match Session::start(self.kind, move || ctx.request_repaint()) {
                Ok(session) => {
                    self.desktop.session = Some(session);
                    if !self.profile.title.trim().is_empty() {
                        self.find();
                    }
                }
                Err(error) => self.notice(error.to_string(), true),
            }
        }

        pub(crate) fn poll(&mut self) {
            let events: Vec<_> = self
                .desktop
                .session
                .as_ref()
                .into_iter()
                .flat_map(Session::poll)
                .collect();
            for event in events {
                match event {
                    Event::Found(windows) => {
                        self.desktop.searching = false;
                        self.desktop.targets = vec![true; windows.len()];
                        self.desktop.source = 0;
                        self.desktop.send_to = usize::from(windows.len() > 1);
                        self.desktop.windows = windows;
                        self.notice(format!("找到 {} 个窗口", self.desktop.windows.len()), false);
                        if self.kind == Kind::Automation {
                            self.refresh_automation_windows();
                        } else {
                            self.configure();
                        }
                    }
                    Event::Running(running) => {
                        self.desktop.running = running;
                        self.desktop.automation.starting = false;
                        if !running {
                            self.desktop.keyboard_source = None;
                            self.desktop.forwarded = 0;
                        }
                    }
                    Event::KeyboardActivity { source, forwarded } => {
                        self.desktop.keyboard_source = source;
                        self.desktop.forwarded = forwarded;
                    }
                    Event::AutomationActivity(sent) => self.desktop.forwarded = sent,
                    Event::AutomationImported(settings, background) => {
                        self.desktop.searching = false;
                        self.profile.automation = Some(settings);
                        self.profile.background = background;
                        self.refresh_automation_windows();
                        self.notice("已导入旧方案，需要时重新选择目标窗口", false);
                    }
                    Event::Notice(status, error) => {
                        self.desktop.searching = false;
                        self.desktop.automation.starting = false;
                        self.notice(status, error);
                    }
                }
            }
        }

        pub(crate) fn find(&mut self) {
            if self.profile.title.trim().is_empty() {
                self.notice("请输入窗口名称", true);
                return;
            }
            self.desktop.windows.clear();
            self.desktop.targets.clear();
            self.desktop.searching = self.command(Command::Find {
                title: self.profile.title.clone(),
                role_title: self.profile.role_title.clone(),
            });
        }

        pub(crate) fn clear_windows(&mut self) {
            self.desktop.windows.clear();
            self.desktop.targets.clear();
            self.status.clear();
            self.command(Command::Clear);
        }

        pub(crate) fn configure(&mut self) {
            let targets = self
                .desktop
                .windows
                .iter()
                .zip(&self.desktop.targets)
                .filter(|(_, enabled)| **enabled)
                .map(|(window, _)| window.clone())
                .collect();
            self.command(Command::Configure(
                self.profile.clone(),
                if self.kind == Kind::Mouse {
                    self.desktop.windows.get(self.desktop.source).cloned()
                } else {
                    None
                },
                targets,
            ));
        }

        pub(crate) fn toggle(&mut self) {
            self.command(Command::Toggle);
        }

        pub(crate) fn send_key(&mut self) {
            if let Some(target) = self.desktop.windows.get(self.desktop.send_to).cloned() {
                match tomato_core::window_sync::Shortcut::parse(&self.desktop.key) {
                    Ok(key) => {
                        self.command(Command::SendKey(target, key, self.profile.background));
                    }
                    Err(error) => self.notice(error.to_string(), true),
                }
            }
        }

        pub(super) fn command(&mut self, command: Command) -> bool {
            let Some(session) = &self.desktop.session else {
                return false;
            };
            if let Err(error) = session.send(command) {
                self.notice(error.to_string(), true);
                false
            } else {
                true
            }
        }

        pub(super) fn notice(&mut self, status: impl Into<String>, error: bool) {
            self.status = status.into();
            self.error = error;
            if self.kind == Kind::Automation {
                let log = &mut self.desktop.automation.log;
                if log.len() == 32 {
                    log.pop_front();
                }
                log.push_back((self.status.clone(), error));
            }
        }
    }
}

#[cfg(windows)]
pub(crate) use windows_desktop::Desktop;

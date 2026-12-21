//! Desktop-local window selection and input forwarding on an owned message thread.
mod automation;
mod identity;
mod input;

use anyhow::{Context, Result, ensure};
pub use automation::AutomationRule;
use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
};
use tomato_core::window_sync::{Kind, Profile, RoleTitle, Shortcut};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        Input::KeyboardAndMouse::{
            MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
        },
        WindowsAndMessaging::*,
    },
};

const MAX_WINDOWS: usize = 32;
const HOTKEY_ID: i32 = 1;
const WAKE: u32 = WM_APP + 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    handle: usize,
    process: u32,
    thread: u32,
    pub title: String,
    pub game: Option<String>,
    pub role: Option<String>,
}

impl Window {
    pub fn process_id(&self) -> u32 {
        self.process
    }

    fn hwnd(&self) -> HWND {
        HWND(self.handle as *mut _)
    }

    fn live(&self) -> bool {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(self.hwnd(), Some(&mut process)) };
        thread == self.thread && process == self.process
    }

    fn focused_child(&self) -> HWND {
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetGUIThreadInfo(self.thread, &mut info).is_ok()
                && !info.hwndFocus.is_invalid()
                && GetAncestor(info.hwndFocus, GA_ROOT) == self.hwnd()
            {
                info.hwndFocus
            } else {
                self.hwnd()
            }
        }
    }
}

pub enum Command {
    Clear,
    Find { title: String, role_title: String },
    Configure(Profile, Option<Window>, Vec<Window>),
    Toggle,
    SendKey(Window, Shortcut, bool),
    StartAutomation(Vec<AutomationRule>, bool),
    ShowWindow(Window),
    ImportAutomation(std::path::PathBuf),
}

pub enum Event {
    Found(Vec<Window>),
    Running(bool),
    KeyboardActivity {
        source: Option<Window>,
        forwarded: u64,
    },
    AutomationActivity(u64),
    AutomationImported(Box<tomato_core::window_sync::automation::Settings>, bool),
    Notice(String, bool),
}

pub struct Session {
    commands: mpsc::SyncSender<Command>,
    events: mpsc::Receiver<Event>,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    thread: AtomicU32,
    stopped: AtomicBool,
}

impl Session {
    pub fn start(kind: Kind, wake_ui: impl Fn() + Send + 'static) -> Result<Self> {
        let (commands, receive) = mpsc::sync_channel(24);
        let (send, events) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("window-input-sync".into())
            .spawn(move || {
                run(kind, receive, send, worker, Box::new(wake_ui));
            })
            .context("无法启动窗口同步线程")?;
        Ok(Self {
            commands,
            events,
            shared,
        })
    }

    pub fn send(&self, command: Command) -> Result<()> {
        self.commands
            .try_send(command)
            .map_err(|_| anyhow::anyhow!("窗口同步线程忙或已关闭"))?;
        self.shared.wake(WAKE);
        Ok(())
    }

    pub fn poll(&self) -> impl Iterator<Item = Event> + '_ {
        self.events.try_iter()
    }
}

impl Shared {
    fn wake(&self, message: u32) {
        let thread = self.thread.load(Ordering::Acquire);
        if thread != 0 {
            let _ = unsafe { PostThreadMessageW(thread, message, WPARAM(0), LPARAM(0)) };
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        self.shared.wake(WM_QUIT);
    }
}

thread_local! { static WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) }; }

struct Worker {
    kind: Kind,
    profile: Profile,
    shortcut: Option<Shortcut>,
    source: Option<Window>,
    targets: Vec<Window>,
    hook: Option<HHOOK>,
    automation: Option<automation::Run>,
    timer: usize,
    inputs: input::Held,
    active_source: Option<usize>,
    forwarded: u64,
    published_activity: (Option<usize>, u64),
    failed: bool,
    events: mpsc::Sender<Event>,
    shared: Arc<Shared>,
    wake_ui: Box<dyn Fn() + Send>,
}

impl Worker {
    fn emit(&self, event: Event) {
        if self.events.send(event).is_ok() {
            (self.wake_ui)();
        }
    }

    fn notice(&self, message: impl Into<String>, error: bool) {
        self.emit(Event::Notice(message.into(), error));
    }

    fn command(&mut self, command: Command) {
        let result = match command {
            Command::Clear => {
                self.clear_windows();
                Ok(())
            }
            Command::Find { title, role_title } => {
                self.clear_windows();
                find(&title, &role_title).map(|windows| self.emit(Event::Found(windows)))
            }
            Command::Configure(profile, source, targets) => {
                self.configure(profile, source, targets)
            }
            Command::Toggle => self.toggle(),
            Command::SendKey(window, shortcut, background) => {
                input::send_key(&window, shortcut, background)
                    .map(|()| self.notice(format!("已向「{}」投递按键", window.title), false))
            }
            Command::StartAutomation(rules, background) => self.start_automation(rules, background),
            Command::ImportAutomation(path) => (|| {
                use std::io::Read;
                const LIMIT: u64 = 128 * 1024;
                let mut bytes = Vec::new();
                std::fs::File::open(path)?
                    .take(LIMIT + 1)
                    .read_to_end(&mut bytes)?;
                ensure!(bytes.len() as u64 <= LIMIT, "旧方案文件过大");
                let (settings, background) =
                    tomato_core::window_sync::automation::import_legacy(&bytes)?;
                self.emit(Event::AutomationImported(Box::new(settings), background));
                Ok(())
            })(),
            Command::ShowWindow(window) => (|| {
                ensure!(window.live(), "该窗口已关闭");
                unsafe {
                    if IsIconic(window.hwnd()).as_bool() {
                        let _ = ShowWindowAsync(window.hwnd(), SW_RESTORE);
                    }
                    SetForegroundWindow(window.hwnd()).ok()
                }
                .context("无法切换到该窗口")
            })(),
        };
        if let Err(error) = result {
            self.notice(format!("{error:#}"), true);
        }
    }

    fn clear_windows(&mut self) {
        self.stop();
        self.unregister();
        self.source = None;
        self.targets.clear();
    }

    fn configure(
        &mut self,
        profile: Profile,
        source: Option<Window>,
        mut targets: Vec<Window>,
    ) -> Result<()> {
        let shortcut = profile.validate(self.kind)?;
        self.stop();
        self.source = source;
        targets.truncate(MAX_WINDOWS);
        self.targets = targets;
        self.profile = profile;
        if self.shortcut != shortcut {
            self.unregister();
            if let Some(shortcut) = shortcut {
                let mut modifiers = MOD_NOREPEAT;
                if shortcut.control {
                    modifiers |= MOD_CONTROL;
                }
                if shortcut.shift {
                    modifiers |= MOD_SHIFT;
                }
                if shortcut.alt {
                    modifiers |= MOD_ALT;
                }
                unsafe { RegisterHotKey(None, HOTKEY_ID, modifiers, u32::from(shortcut.key)) }
                    .context("启动快捷键无法注册，可能已被占用")?;
                self.shortcut = Some(shortcut);
            }
        }
        Ok(())
    }

    fn toggle(&mut self) -> Result<()> {
        if self.kind == Kind::Automation {
            self.stop();
            self.notice("自动按键已停止", false);
            return Ok(());
        }
        if self.hook.is_some() {
            self.stop();
            self.notice("同步已停止", false);
            return Ok(());
        }
        ensure!(
            self.has_live_windows(),
            match self.kind {
                Kind::Keyboard => "请选择至少两个仍打开的同步窗口",
                Kind::Mouse => "请选择仍打开的主窗口和至少一个目标窗口",
                Kind::Automation => unreachable!(),
            }
        );
        let (id, callback): (WINDOWS_HOOK_ID, HOOKPROC) = match self.kind {
            Kind::Keyboard => (WH_KEYBOARD_LL, Some(keyboard)),
            Kind::Mouse => (WH_MOUSE_LL, Some(mouse)),
            Kind::Automation => unreachable!(),
        };
        self.hook =
            Some(unsafe { SetWindowsHookExW(id, callback, None, 0) }.context("无法启动输入同步")?);
        self.timer = unsafe { SetTimer(None, 0, 250, None) };
        if self.timer == 0 {
            self.stop();
            anyhow::bail!("无法启动窗口状态监测");
        }
        self.emit(Event::Running(true));
        self.notice(
            match self.kind {
                Kind::Keyboard => "同步中，可切到任一勾选窗口操作",
                Kind::Mouse => "同步中，切到主窗口后操作",
                Kind::Automation => unreachable!(),
            },
            false,
        );
        self.tick();
        Ok(())
    }

    fn start_automation(&mut self, rules: Vec<AutomationRule>, background: bool) -> Result<()> {
        ensure!(
            self.kind == Kind::Automation && self.automation.is_none(),
            "自动按键已在运行或工具不匹配"
        );
        let run = automation::Run::start(rules, background, std::time::Instant::now())?;
        self.timer = unsafe { SetTimer(None, 0, 50, None) };
        ensure!(self.timer != 0, "无法启动自动按键计时器");
        self.automation = Some(run);
        self.failed = false;
        self.emit(Event::Running(true));
        self.notice(
            if background {
                "自动按键运行中 · 后台模式"
            } else {
                "自动按键运行中 · 目标窗口在前台时执行"
            },
            false,
        );
        Ok(())
    }

    fn stop(&mut self) {
        let mut running = self.automation.take().is_some();
        if let Some(hook) = self.hook.take() {
            let _ = unsafe { UnhookWindowsHookEx(hook) };
            running = true;
            self.inputs.release();
            self.active_source = None;
            self.forwarded = 0;
            self.published_activity = (None, 0);
        }
        if self.timer != 0 {
            let _ = unsafe { KillTimer(None, std::mem::take(&mut self.timer)) };
        }
        if running {
            self.emit(Event::Running(false));
        }
    }

    fn unregister(&mut self) {
        if self.shortcut.take().is_some() {
            let _ = unsafe { UnregisterHotKey(None, HOTKEY_ID) };
        }
    }

    fn has_live_windows(&self) -> bool {
        match self.kind {
            Kind::Keyboard => {
                self.targets
                    .iter()
                    .filter(|window| window.live())
                    .take(2)
                    .count()
                    == 2
            }
            Kind::Mouse => self.source.as_ref().is_some_and(|source| {
                source.live()
                    && self
                        .targets
                        .iter()
                        .any(|target| target.handle != source.handle && target.live())
            }),
            Kind::Automation => false,
        }
    }

    fn focus_source(&mut self, active: HWND) -> Option<usize> {
        let windows = match self.kind {
            Kind::Keyboard => self.targets.as_slice(),
            Kind::Mouse => self.source.as_slice(),
            Kind::Automation => return None,
        };
        let source = if active.is_invalid() {
            None
        } else {
            windows
                .iter()
                .find(|window| window.hwnd() == active && window.live())
                .or_else(|| {
                    // An owned popup can have focus while still belonging to the selected window.
                    let owner = unsafe { GetAncestor(active, GA_ROOTOWNER) };
                    let mut process = 0;
                    unsafe { GetWindowThreadProcessId(active, Some(&mut process)) };
                    windows.iter().find(|window| {
                        window.hwnd() == owner && window.process == process && window.live()
                    })
                })
                .map(|window| window.handle)
        };
        if source != self.active_source {
            self.inputs.release();
            self.active_source = source;
        }
        source
    }

    fn tick(&mut self) {
        if let Some(run) = &mut self.automation {
            match run.tick(std::time::Instant::now(), foreground()) {
                Some((sent, failed)) => {
                    if let Some(sent) = sent {
                        self.emit(Event::AutomationActivity(sent));
                    }
                    if failed && !self.failed {
                        self.notice("有目标窗口未接受自动按键消息", true);
                    }
                    if sent.is_some() || failed {
                        self.failed = failed;
                    }
                }
                None => {
                    self.stop();
                    self.notice("所有目标窗口均已关闭，自动按键已停止", false);
                }
            }
            return;
        }
        if self.hook.is_some() {
            if !self.has_live_windows() {
                self.stop();
                self.notice("可用同步窗口不足，同步已停止", true);
            } else {
                self.focus_source(foreground());
                let activity = (self.active_source, self.forwarded);
                if self.kind == Kind::Keyboard && activity != self.published_activity {
                    self.published_activity = activity;
                    let source = self
                        .targets
                        .iter()
                        .find(|window| Some(window.handle) == activity.0)
                        .cloned();
                    self.emit(Event::KeyboardActivity {
                        source,
                        forwarded: activity.1,
                    });
                }
            }
        }
        if std::mem::take(&mut self.failed) {
            self.notice("有目标窗口未接受输入消息", true);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        self.unregister();
    }
}

fn run(
    kind: Kind,
    receive: mpsc::Receiver<Command>,
    events: mpsc::Sender<Event>,
    shared: Arc<Shared>,
    wake_ui: Box<dyn Fn() + Send>,
) {
    let mut message = MSG::default();
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        shared.thread.store(GetCurrentThreadId(), Ordering::Release);
    }
    WORKER.with(|slot| {
        *slot.borrow_mut() = Some(Worker {
            kind,
            profile: Profile::default(),
            shortcut: None,
            source: None,
            targets: Vec::new(),
            hook: None,
            automation: None,
            timer: 0,
            inputs: Default::default(),
            active_source: None,
            forwarded: 0,
            published_activity: (None, 0),
            failed: false,
            events,
            shared: shared.clone(),
            wake_ui,
        })
    });
    while !shared.stopped.load(Ordering::Acquire) {
        WORKER.with(|slot| {
            let mut slot = slot.borrow_mut();
            let worker = slot.as_mut().unwrap();
            if message.message == WM_HOTKEY && message.wParam.0 == HOTKEY_ID as usize {
                worker.command(Command::Toggle);
            } else if message.message == WM_TIMER {
                worker.tick();
            }
            for command in receive.try_iter() {
                if shared.stopped.load(Ordering::Acquire) {
                    break;
                }
                worker.command(command);
            }
        });
        if shared.stopped.load(Ordering::Acquire)
            || unsafe { GetMessageW(&mut message, None, 0, 0) }.0 <= 0
        {
            break;
        }
    }
    shared.thread.store(0, Ordering::Release);
    WORKER.with(|slot| {
        slot.borrow_mut().take();
    });
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        if event.flags.0 & LLKHF_INJECTED.0 == 0 {
            on_input(|worker, source| input::keyboard(worker, source, w.0 as u32, event));
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
        if event.flags & 1 == 0 {
            on_input(|worker, _| input::mouse(worker, w.0 as u32, event.pt));
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

fn on_input(action: impl FnOnce(&mut Worker, usize)) {
    WORKER.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut()
            && let Some(worker) = slot.as_mut()
            && !worker.shared.stopped.load(Ordering::Acquire)
            && let Some(source) = worker.focus_source(foreground())
        {
            action(worker, source);
        }
    });
}

fn foreground() -> HWND {
    unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) }
}

fn find(query: &str, role_title: &str) -> Result<Vec<Window>> {
    let query = query.trim().to_lowercase();
    ensure!(!query.is_empty(), "请输入窗口名称");
    let role_title = RoleTitle::parse_optional(role_title)?;
    let mut search = Search {
        query,
        windows: Vec::new(),
    };
    unsafe {
        EnumWindows(
            Some(visit_window),
            LPARAM((&mut search as *mut Search) as isize),
        )
    }
    .context("无法枚举桌面窗口")?;
    identity::identify(&mut search.windows, role_title.as_ref());
    search.windows.sort_by(|a, b| {
        a.title
            .cmp(&b.title)
            .then(a.role.cmp(&b.role))
            .then(a.process.cmp(&b.process))
            .then(a.handle.cmp(&b.handle))
    });
    Ok(search.windows)
}

struct Search {
    query: String,
    windows: Vec<Window>,
}

unsafe extern "system" fn visit_window(hwnd: HWND, argument: LPARAM) -> windows::core::BOOL {
    let search = unsafe { &mut *(argument.0 as *mut Search) };
    if search.windows.len() < MAX_WINDOWS && unsafe { IsWindowVisible(hwnd) }.as_bool() {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
        if process != 0 && process != unsafe { GetCurrentProcessId() } {
            let mut buffer = [0u16; 512];
            let len = unsafe { GetWindowTextW(hwnd, &mut buffer) }.max(0) as usize;
            let title = String::from_utf16_lossy(&buffer[..len]);
            if title.to_lowercase().contains(&search.query) {
                search.windows.push(Window {
                    handle: hwnd.0 as usize,
                    process,
                    thread,
                    title,
                    game: None,
                    role: None,
                });
            }
        }
    }
    true.into()
}

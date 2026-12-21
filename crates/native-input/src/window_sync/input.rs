use super::*;
use std::collections::BTreeMap;
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{MapWindowPoints, ScreenToClient},
    UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MAPVK_VK_TO_VSC_EX, MapVirtualKeyW, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL,
        VK_LMENU, VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT,
    },
};

#[derive(Default)]
pub(super) struct Held {
    keys: BTreeMap<u32, (KeyMessage, Vec<Recipient>)>,
    buttons: [Vec<(Recipient, LPARAM)>; 2],
}

#[derive(Clone)]
struct Recipient {
    root: Window,
    child: HWND,
}

impl Recipient {
    fn key(window: &Window) -> Self {
        Self {
            root: window.clone(),
            child: window.focused_child(),
        }
    }

    fn post(&self, message: u32, value: WPARAM, data: LPARAM) -> Result<()> {
        ensure!(
            self.root.live() && unsafe { GetAncestor(self.child, GA_ROOT) } == self.root.hwnd(),
            "目标窗口已关闭"
        );
        unsafe { PostMessageW(Some(self.child), message, value, data) }
            .context("窗口拒绝接收输入消息")
    }
}

#[derive(Clone, Copy)]
struct KeyMessage {
    key: u32,
    scan: u32,
    extended: bool,
    system: bool,
    alt_down: bool,
}

impl KeyMessage {
    fn post(self, target: &Recipient, down: bool, repeated: bool) -> Result<()> {
        let message = match (self.system, down) {
            (false, true) => WM_KEYDOWN,
            (false, false) => WM_KEYUP,
            (true, true) => WM_SYSKEYDOWN,
            (true, false) => WM_SYSKEYUP,
        };
        let data = 1
            | ((self.scan & 0xff) << 16)
            | (u32::from(self.extended) << 24)
            | (u32::from(self.alt_down) << 29)
            | (u32::from(repeated || !down) << 30)
            | (u32::from(!down) << 31);
        // Window messages use generic modifier codes. The scan and extended flag retain the side,
        // while the hook's original key code keeps each physical key's lifetime separate.
        let virtual_key = match VIRTUAL_KEY(self.key as u16) {
            VK_LSHIFT | VK_RSHIFT => VK_SHIFT.0.into(),
            VK_LCONTROL | VK_RCONTROL => VK_CONTROL.0.into(),
            VK_LMENU | VK_RMENU => VK_MENU.0.into(),
            _ => self.key,
        };
        target.post(
            message,
            WPARAM(virtual_key as usize),
            LPARAM(data as i32 as isize),
        )
    }

    fn from_shortcut(key: u16, alt_down: bool) -> Self {
        let scan = unsafe { MapVirtualKeyW(u32::from(key), MAPVK_VK_TO_VSC_EX) };
        Self {
            key: u32::from(key),
            scan,
            extended: scan >> 8 == 0xe0,
            system: alt_down || key == VK_MENU.0,
            alt_down,
        }
    }
}

fn pressed(key: u16) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}

pub(super) fn send_key(window: &Window, shortcut: Shortcut, background: bool) -> Result<()> {
    ensure!(window.live(), "目标窗口已关闭，请重新查找");
    if !background && foreground() != window.hwnd() {
        unsafe { SetForegroundWindow(window.hwnd()) }
            .ok()
            .context("无法切换到目标窗口")?;
    }
    let target = Recipient::key(window);
    let mut down = Vec::new();
    let mut alt_down = false;
    let mut result = Ok(());
    for code in [
        shortcut.control.then_some(VK_CONTROL.0),
        shortcut.shift.then_some(VK_SHIFT.0),
        shortcut.alt.then_some(VK_MENU.0),
        Some(shortcut.key),
    ]
    .into_iter()
    .flatten()
    {
        let key = KeyMessage::from_shortcut(code, alt_down);
        result = key.post(&target, true, false);
        if result.is_err() {
            break;
        }
        down.push(key);
        alt_down |= code == VK_MENU.0;
    }
    for key in down.into_iter().rev() {
        let release = key.post(&target, false, false);
        result = result.and(release);
    }
    result
}

pub(super) fn keyboard(worker: &mut Worker, source: usize, message: u32, event: &KBDLLHOOKSTRUCT) {
    let down = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
    let vk = event.vkCode;
    if !down {
        if let Some((key, recipients)) = worker.inputs.keys.remove(&vk) {
            for target in recipients {
                worker.failed |= key.post(&target, false, false).is_err();
            }
        }
        return;
    }
    if worker.shortcut.is_some_and(|shortcut| {
        u32::from(shortcut.key) == vk
            && pressed(VK_CONTROL.0) == shortcut.control
            && pressed(VK_SHIFT.0) == shortcut.shift
            && pressed(VK_MENU.0) == shortcut.alt
    }) {
        return;
    }
    if let Some((key, recipients)) = worker.inputs.keys.get(&vk) {
        let mut forwarded = false;
        for target in recipients {
            let delivered = key.post(target, true, true).is_ok();
            worker.failed |= !delivered;
            forwarded |= delivered;
        }
        worker.forwarded = worker.forwarded.saturating_add(u64::from(forwarded));
        return;
    }
    let key = KeyMessage {
        key: vk,
        scan: event.scanCode,
        extended: event.flags.0 & LLKHF_EXTENDED.0 != 0,
        system: message == WM_SYSKEYDOWN,
        alt_down: event.flags.0 & LLKHF_ALTDOWN.0 != 0,
    };
    let mut recipients = Vec::new();
    for window in worker
        .targets
        .iter()
        .filter(|target| target.handle != source && target.live())
    {
        let target = Recipient::key(window);
        if key.post(&target, true, false).is_ok() {
            recipients.push(target);
        } else {
            worker.failed = true;
        }
    }
    if !recipients.is_empty() {
        worker.forwarded = worker.forwarded.saturating_add(1);
        worker.inputs.keys.insert(vk, (key, recipients));
    }
}

const BUTTONS: [(u32, u32, usize); 2] = [
    (WM_LBUTTONDOWN, WM_LBUTTONUP, 1),
    (WM_RBUTTONDOWN, WM_RBUTTONUP, 2),
];

impl Held {
    pub(super) fn release(&mut self) {
        for (_, (key, recipients)) in std::mem::take(&mut self.keys) {
            for target in recipients {
                let _ = key.post(&target, false, false);
            }
        }
        for (index, held) in self.buttons.iter_mut().enumerate() {
            for (target, position) in held.drain(..) {
                let _ = target.post(BUTTONS[index].1, WPARAM(0), position);
            }
        }
    }

    fn mouse_flags(&self) -> usize {
        self.buttons
            .iter()
            .zip(BUTTONS)
            .filter(|(held, _)| !held.is_empty())
            .map(|(_, (_, _, flag))| flag)
            .sum()
    }
}

pub(super) fn mouse(worker: &mut Worker, message: u32, position: POINT) {
    if message == WM_MOUSEMOVE {
        if worker.inputs.mouse_flags() == 0 {
            return;
        }
        let flags = WPARAM(worker.inputs.mouse_flags());
        let Some(point) = source_point(worker, position) else {
            return;
        };
        for held in &mut worker.inputs.buttons {
            for (target, last) in held {
                if let Some(position) = target_point(target.root.hwnd(), point) {
                    *last = child_position(target.root.hwnd(), target.child, position);
                    worker.failed |= target.post(WM_MOUSEMOVE, flags, *last).is_err();
                }
            }
        }
        return;
    }
    let Some((index, (down, up, flag))) = BUTTONS
        .into_iter()
        .enumerate()
        .find(|(_, (down, up, _))| message == *down || message == *up)
    else {
        return;
    };
    if message == up {
        let held = std::mem::take(&mut worker.inputs.buttons[index]);
        let flags = WPARAM(worker.inputs.mouse_flags());
        for (target, last) in held {
            worker.failed |= target.post(up, flags, last).is_err();
        }
        return;
    }
    if (index == 0 && !worker.profile.left)
        || (index == 1 && !worker.profile.right)
        || !worker.inputs.buttons[index].is_empty()
    {
        return;
    }
    let Some(point) = source_point(worker, position) else {
        return;
    };
    let source = worker.source.as_ref().unwrap().handle;
    let flags = WPARAM(worker.inputs.mouse_flags() | flag);
    for window in worker
        .targets
        .iter()
        .filter(|target| target.handle != source && target.live())
    {
        let Some(position) = target_point(window.hwnd(), point) else {
            continue;
        };
        let root = window.hwnd();
        let child = unsafe {
            ChildWindowFromPointEx(
                root,
                position,
                CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
            )
        };
        let target = Recipient {
            root: window.clone(),
            child: if child.is_invalid() { root } else { child },
        };
        let position = child_position(root, target.child, position);
        if target.post(down, flags, position).is_ok() {
            worker.inputs.buttons[index].push((target, position));
        } else {
            worker.failed = true;
        }
    }
}

fn source_point(worker: &Worker, mut screen: POINT) -> Option<(POINT, RECT)> {
    let source = worker.source.as_ref()?.hwnd();
    let rect = client_rect(source)?;
    if !unsafe { ScreenToClient(source, &mut screen) }.as_bool()
        || !(0..rect.right).contains(&screen.x)
        || !(0..rect.bottom).contains(&screen.y)
    {
        return None;
    }
    Some((screen, rect))
}

fn client_rect(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    unsafe { GetClientRect(window, &mut rect) }.ok()?;
    (rect.right > 0 && rect.bottom > 0).then_some(rect)
}

fn target_point(target: HWND, (source, source_rect): (POINT, RECT)) -> Option<POINT> {
    let target = client_rect(target)?;
    let scale =
        |point, actual, extent| (i64::from(point) * i64::from(extent) / i64::from(actual)) as i32;
    Some(POINT {
        x: scale(source.x, source_rect.right, target.right),
        y: scale(source.y, source_rect.bottom, target.bottom),
    })
}

fn child_position(root: HWND, child: HWND, mut point: POINT) -> LPARAM {
    if root != child {
        unsafe { MapWindowPoints(Some(root), Some(child), std::slice::from_mut(&mut point)) };
    }
    let low = u32::from(point.x as u16);
    let high = u32::from(point.y as u16) << 16;
    LPARAM((low | high) as i32 as isize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{Win32::Graphics::Gdi::ClientToScreen, core::w};

    struct Fixture(Window);

    impl Fixture {
        fn create(width: i32, height: i32) -> Result<Self> {
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!("Tomato input fixture"),
                    WS_POPUP,
                    20,
                    20,
                    width,
                    height,
                    None,
                    None,
                    None,
                    None,
                )
            }?;
            let mut process = 0;
            let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
            Ok(Self(Window {
                handle: hwnd.0 as usize,
                process,
                thread,
                title: "Tomato input fixture".into(),
                game: None,
                role: None,
            }))
        }

        fn message(&self, first: u32, last: u32) -> Option<MSG> {
            let mut message = MSG::default();
            unsafe { PeekMessageW(&mut message, Some(self.0.hwnd()), first, last, PM_REMOVE) }
                .as_bool()
                .then_some(message)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0.hwnd()) };
        }
    }

    fn fixture_worker(kind: Kind, source: Option<Window>, targets: Vec<Window>) -> Worker {
        let (events, _) = mpsc::channel();
        Worker {
            kind,
            profile: Profile::default(),
            shortcut: None,
            source,
            targets,
            hook: None,
            automation: None,
            timer: 0,
            inputs: Default::default(),
            active_source: None,
            forwarded: 0,
            published_activity: (None, 0),
            failed: false,
            events,
            shared: Arc::default(),
            wake_ui: Box::new(|| {}),
        }
    }

    #[test]
    fn keyboard_sync_mirrors_between_selected_windows_and_releases_on_focus_change() -> Result<()> {
        let first = Fixture::create(320, 160)?;
        let second = Fixture::create(320, 160)?;
        let unselected = Fixture::create(320, 160)?;
        let mut worker = fixture_worker(
            Kind::Keyboard,
            None,
            vec![first.0.clone(), second.0.clone()],
        );
        let key = KBDLLHOOKSTRUCT {
            vkCode: u32::from(b'A'),
            scanCode: 30,
            ..Default::default()
        };
        let active = worker.focus_source(first.0.hwnd()).unwrap();
        keyboard(&mut worker, active, WM_KEYDOWN, &key);
        assert_eq!(
            second.message(WM_KEYFIRST, WM_KEYLAST).unwrap().message,
            WM_KEYDOWN
        );
        assert!(first.message(WM_KEYFIRST, WM_KEYLAST).is_none());

        let active = worker.focus_source(second.0.hwnd()).unwrap();
        assert_eq!(
            second.message(WM_KEYFIRST, WM_KEYLAST).unwrap().message,
            WM_KEYUP
        );
        keyboard(&mut worker, active, WM_KEYDOWN, &key);
        keyboard(&mut worker, active, WM_KEYUP, &key);
        assert_eq!(
            first.message(WM_KEYFIRST, WM_KEYLAST).unwrap().message,
            WM_KEYDOWN
        );
        assert_eq!(
            first.message(WM_KEYFIRST, WM_KEYLAST).unwrap().message,
            WM_KEYUP
        );
        assert_eq!(worker.forwarded, 2);
        assert!(worker.focus_source(unselected.0.hwnd()).is_none());
        assert!(unselected.message(WM_KEYFIRST, WM_KEYLAST).is_none());
        Ok(())
    }

    #[test]
    fn keyboard_sync_posts_modifier_messages_with_the_original_scan_and_release() -> Result<()> {
        let source = Fixture::create(320, 160)?;
        let target = Fixture::create(320, 160)?;
        let mut worker = fixture_worker(
            Kind::Keyboard,
            None,
            vec![source.0.clone(), target.0.clone()],
        );
        let active = worker.focus_source(source.0.hwnd()).unwrap();
        let letter = VIRTUAL_KEY(u16::from(b'A'));
        for (message, physical, conventional, scan, extended) in [
            (WM_KEYDOWN, VK_LSHIFT, VK_SHIFT, 0x2a, false),
            (WM_KEYDOWN, VK_RSHIFT, VK_SHIFT, 0x36, false),
            (WM_KEYUP, VK_LSHIFT, VK_SHIFT, 0x2a, false),
            (WM_KEYDOWN, letter, letter, 0x1e, false),
            (WM_KEYUP, letter, letter, 0x1e, false),
            (WM_KEYUP, VK_RSHIFT, VK_SHIFT, 0x36, false),
            (WM_KEYDOWN, VK_RCONTROL, VK_CONTROL, 0x1d, true),
            (WM_KEYUP, VK_RCONTROL, VK_CONTROL, 0x1d, true),
            (WM_SYSKEYDOWN, VK_RMENU, VK_MENU, 0x38, true),
            (WM_SYSKEYUP, VK_RMENU, VK_MENU, 0x38, true),
        ] {
            let flags = if extended {
                LLKHF_EXTENDED
            } else {
                Default::default()
            };
            keyboard(
                &mut worker,
                active,
                message,
                &KBDLLHOOKSTRUCT {
                    vkCode: physical.0.into(),
                    scanCode: scan,
                    flags,
                    ..Default::default()
                },
            );
            let posted = target
                .message(WM_KEYFIRST, WM_KEYLAST)
                .expect("key message");
            assert_eq!(
                (posted.message, posted.wParam.0),
                (message, conventional.0.into())
            );
            let flags = posted.lParam.0 as u32;
            assert_eq!((flags >> 16) & 0xff, scan);
            assert_eq!((flags >> 24) & 1, u32::from(extended));
            assert_eq!(
                flags >> 30,
                if matches!(message, WM_KEYUP | WM_SYSKEYUP) {
                    3
                } else {
                    0
                }
            );
        }
        assert!(worker.inputs.keys.is_empty());
        assert!(source.message(WM_KEYFIRST, WM_KEYLAST).is_none());
        assert!(target.message(WM_KEYFIRST, WM_KEYLAST).is_none());
        Ok(())
    }

    #[test]
    fn keyboard_session_starts_the_real_hook_for_two_selected_windows() -> Result<()> {
        let first = Fixture::create(320, 160)?;
        let second = Fixture::create(320, 160)?;
        let session = Session::start(Kind::Keyboard, || {})?;
        session.send(Command::Configure(
            Profile {
                title: "Tomato input fixture".into(),
                ..Default::default()
            },
            None,
            vec![first.0.clone(), second.0.clone()],
        ))?;
        let wait_for = |expected| -> Result<()> {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while std::time::Instant::now() < deadline {
                for event in session.poll() {
                    match event {
                        Event::Running(running) if running == expected => return Ok(()),
                        Event::Notice(error, true) => anyhow::bail!("{error}"),
                        _ => {}
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            anyhow::bail!("window sync did not change to running={expected}");
        };
        session.send(Command::Toggle)?;
        wait_for(true)?;
        session.send(Command::Toggle)?;
        wait_for(false)?;
        Ok(())
    }

    #[test]
    fn automated_keys_keep_slot_deadlines_and_do_not_send_while_paused() -> Result<()> {
        use super::super::automation::{AutomationRule, Run};
        use std::time::{Duration, Instant};
        let first = Fixture::create(320, 160)?;
        let second = Fixture::create(320, 160)?;
        let now = Instant::now();
        let at = |milliseconds| now + Duration::from_millis(milliseconds);
        let mut run = Run::start(
            vec![
                AutomationRule {
                    key: Shortcut::parse("Shift+1")?,
                    every: Duration::from_millis(100),
                    targets: vec![first.0.clone()],
                },
                AutomationRule {
                    key: Shortcut::parse("F2")?,
                    every: Duration::from_millis(400),
                    targets: vec![second.0.clone()],
                },
            ],
            false,
            now,
        )?;
        assert_eq!(run.tick(at(99), first.0.hwnd()), Some((None, false)));
        assert_eq!(run.tick(at(350), HWND::default()), Some((None, false)));
        assert!(first.message(WM_KEYFIRST, WM_KEYLAST).is_none());
        assert!(second.message(WM_KEYFIRST, WM_KEYLAST).is_none());
        assert_eq!(run.tick(at(350), second.0.hwnd()), Some((Some(1), false)));
        for (message, key) in [
            (WM_KEYDOWN, usize::from(VK_SHIFT.0)),
            (WM_KEYDOWN, usize::from(b'1')),
            (WM_KEYUP, usize::from(b'1')),
            (WM_KEYUP, usize::from(VK_SHIFT.0)),
        ] {
            let posted = first.message(WM_KEYFIRST, WM_KEYLAST).unwrap();
            assert_eq!((posted.message, posted.wParam.0), (message, key));
        }
        assert!(first.message(WM_KEYFIRST, WM_KEYLAST).is_none());
        assert_eq!(run.tick(at(400), first.0.hwnd()), Some((Some(2), false)));
        assert_eq!(
            second.message(WM_KEYFIRST, WM_KEYLAST).unwrap().wParam.0,
            0x71
        );
        assert!(first.message(WM_KEYFIRST, WM_KEYLAST).is_none());
        drop(first);
        drop(second);
        assert_eq!(run.tick(at(500), HWND::default()), None);
        Ok(())
    }

    #[test]
    fn window_sync_posts_background_key_pairs_and_maps_only_enabled_mouse_buttons() -> Result<()> {
        let source = Fixture::create(400, 200)?;
        let target = Fixture::create(200, 100)?;
        let previous_foreground = foreground();
        send_key(&target.0, Shortcut::parse("Ctrl+F8")?, true)?;
        for (message, key) in [
            (WM_KEYDOWN, VK_CONTROL.0),
            (WM_KEYDOWN, 0x77),
            (WM_KEYUP, 0x77),
            (WM_KEYUP, VK_CONTROL.0),
        ] {
            let input = target
                .message(WM_KEYFIRST, WM_KEYLAST)
                .expect("key message");
            assert_eq!((input.message, input.wParam.0), (message, usize::from(key)));
            assert_eq!(
                (input.lParam.0 as u32) >> 31,
                u32::from(message == WM_KEYUP)
            );
        }
        assert_eq!(foreground(), previous_foreground);

        let mut worker = fixture_worker(
            Kind::Mouse,
            Some(source.0.clone()),
            vec![source.0.clone(), target.0.clone()],
        );
        worker.profile.right = false;
        let mut position = POINT { x: 100, y: 40 };
        assert!(unsafe { ClientToScreen(source.0.hwnd(), &mut position) }.as_bool());
        mouse(&mut worker, WM_RBUTTONDOWN, position);
        assert!(target.message(WM_MOUSEFIRST, WM_MOUSELAST).is_none());
        mouse(&mut worker, WM_LBUTTONDOWN, position);
        worker.inputs.release();
        for expected in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            let input = target
                .message(WM_MOUSEFIRST, WM_MOUSELAST)
                .expect("button message");
            assert_eq!(input.message, expected);
            assert_eq!(
                (input.lParam.0 & 0xffff, (input.lParam.0 >> 16) & 0xffff),
                (50, 20)
            );
        }
        assert!(source.message(WM_MOUSEFIRST, WM_MOUSELAST).is_none());
        Ok(())
    }
}

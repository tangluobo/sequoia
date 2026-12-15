use super::{Action, Event, OWNER};
use anyhow::{Context, Result};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use std::sync::Once;

fn bindings() -> [(HotKey, Action); 3] {
    let modifiers = Some(Modifiers::CONTROL | Modifiers::SHIFT);
    [
        (HotKey::new(modifiers, Code::F9), Action::Start),
        (HotKey::new(modifiers, Code::F10), Action::Pause),
        (HotKey::new(modifiers, Code::F11), Action::Stop),
    ]
}

pub(super) struct Registration {
    manager: GlobalHotKeyManager,
    keys: [HotKey; 3],
}

impl Registration {
    pub(super) fn open() -> Result<Self> {
        static INSTALL_HANDLER: Once = Once::new();
        INSTALL_HANDLER.call_once(|| {
            GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
                if event.state == HotKeyState::Pressed
                    && let Some((_, action)) =
                        bindings().into_iter().find(|(key, _)| key.id() == event.id)
                    && let Some(dispatch) = OWNER.lock().ok().and_then(|owner| owner.upgrade())
                {
                    dispatch.send(Event::Action(action));
                }
            }));
        });
        let manager = GlobalHotKeyManager::new().context("无法初始化全局快捷键")?;
        let registration = Self {
            manager,
            keys: bindings().map(|(key, _)| key),
        };
        for key in &registration.keys {
            registration
                .manager
                .register(*key)
                .with_context(|| format!("无法注册全局快捷键 {key}"))?;
        }
        Ok(registration)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = self.manager.unregister_all(&self.keys);
    }
}

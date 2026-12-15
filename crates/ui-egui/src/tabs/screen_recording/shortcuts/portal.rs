use super::{Action, Dispatch, Event, KEYS};
use anyhow::{Context, Result};
use ashpd::desktop::{
    Session,
    global_shortcuts::{GlobalShortcuts, NewShortcut},
};
use futures_util::{StreamExt, pin_mut};
use std::sync::Weak;
use tokio::sync::oneshot;

pub(super) fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE")
            .is_ok_and(|value| value.eq_ignore_ascii_case("wayland"))
}

pub(super) fn start(
    runtime: &tokio::runtime::Handle,
    owner: Weak<Dispatch>,
) -> oneshot::Sender<()> {
    let (close, mut closed) = oneshot::channel();
    runtime.spawn(async move {
        if let Err(error) = run(&owner, &mut closed).await
            && let Some(dispatch) = owner.upgrade()
        {
            dispatch.send(Event::Failed(format!(
                "无法启用 Wayland 全局快捷键：{error:#}"
            )));
        }
    });
    close
}

async fn run(owner: &Weak<Dispatch>, close: &mut oneshot::Receiver<()>) -> Result<()> {
    let portal = GlobalShortcuts::new()
        .await
        .context("桌面环境未提供全局快捷键门户")?;
    let session = portal.create_session(Default::default()).await?;
    let result = tokio::select! {
        _ = close => Ok(()),
        result = listen(&portal, &session, owner) => result,
    };
    let _ = session.close().await;
    result
}

async fn listen(
    portal: &GlobalShortcuts,
    session: &Session<GlobalShortcuts>,
    owner: &Weak<Dispatch>,
) -> Result<()> {
    let activated = portal.receive_activated().await?;
    let closed = session.receive_closed().await?;
    let choices = KEYS.map(|(action, label, number)| {
        NewShortcut::new(id(action), label)
            .preferred_trigger(format!("CTRL+SHIFT+F{number}").as_str())
    });
    let response = portal
        .bind_shortcuts(session, &choices, None, Default::default())
        .await?
        .response()?;
    let labels = KEYS.map(|(action, label, _)| {
        response
            .shortcuts()
            .iter()
            .find(|shortcut| shortcut.id() == id(action))
            .map_or_else(
                || format!("{label} 未绑定"),
                |shortcut| format!("{label} {}", shortcut.trigger_description()),
            )
    });
    if let Some(dispatch) = owner.upgrade() {
        dispatch.send(Event::Ready(labels));
    }
    pin_mut!(activated, closed);
    loop {
        tokio::select! {
            event = activated.next() => {
                let event = event.context("系统快捷键事件流已结束")?;
                if let Some((action, _, _)) = KEYS.iter().find(|(action, _, _)| id(*action) == event.shortcut_id())
                    && let Some(dispatch) = owner.upgrade()
                {
                    dispatch.send(Event::Action(*action));
                }
            }
            _ = closed.next() => anyhow::bail!("系统已关闭快捷键会话"),
        }
    }
}

fn id(action: Action) -> &'static str {
    match action {
        Action::Start => "tomato-recording-start",
        Action::Pause => "tomato-recording-pause",
        Action::Stop => "tomato-recording-stop",
    }
}

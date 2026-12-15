//! Session lifetime for keyboard-invoked scripts and local executables.
use std::path::PathBuf;
use tomato_core::ssh_terminal::keymap::{Kind, LocalAction};
use tomato_services::terminal::{
    Status, Terminal,
    key_action::{Event, Task},
};

#[derive(Default)]
pub(crate) struct State {
    queued: Option<(LocalAction, Option<PathBuf>)>,
    running: Option<Task>,
}

impl State {
    pub(crate) fn request(
        &mut self,
        action: LocalAction,
        directory: Option<PathBuf>,
        allowed: bool,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(allowed, "请先在会话的键盘设置中允许本地动作");
        anyhow::ensure!(
            self.running.is_none() && self.queued.is_none(),
            "当前会话已有脚本或程序正在启动"
        );
        self.queued = Some((action, directory));
        Ok(())
    }

    pub(crate) fn running(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }

    pub(crate) fn cancel(&mut self) {
        self.queued = None;
        self.running = None;
    }

    pub(crate) fn poll(
        &mut self,
        runtime: Option<&tokio::runtime::Runtime>,
        ctx: &egui::Context,
        terminal: &mut Terminal,
        screen: &vt100::Screen,
    ) -> anyhow::Result<()> {
        if terminal.status() != Status::Ready {
            self.cancel();
            return Ok(());
        }
        if let Some((action, directory)) = self.queued.take() {
            let runtime = runtime.ok_or_else(|| anyhow::anyhow!("后台运行时不可用"))?;
            let script = action.kind == Kind::Script;
            let context = ctx.clone();
            let task = Task::start(runtime.handle(), action, directory, move || {
                context.request_repaint()
            });
            if script {
                let text = screen.contents();
                let bytes = text.as_bytes();
                task.observe(&bytes[bytes.len().saturating_sub(64 * 1024)..]);
            }
            self.running = Some(task);
        }
        while let Some(event) = self.running.as_mut().and_then(Task::try_event) {
            match event {
                Event::Send(value) => {
                    if let Err(error) = terminal.write(&value) {
                        self.running = None;
                        return Err(error);
                    }
                }
                Event::Finished(result) => {
                    self.running = None;
                    return result;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn observe(&mut self, data: &[u8]) -> anyhow::Result<()> {
        if self
            .running
            .as_ref()
            .is_some_and(|task| !task.observe(data))
        {
            self.running = None;
            anyhow::bail!("终端脚本读取速度不足，已停止脚本");
        }
        Ok(())
    }
}

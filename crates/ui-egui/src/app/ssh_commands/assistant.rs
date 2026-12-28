use super::super::{ai_models, *};
use tomato_services::commands::{CommandHandler, Engine};
use tomato_services::terminal::command_line::{self, Diagnostic};

type Suggestion = tokio::sync::oneshot::Receiver<anyhow::Result<String>>;

struct Generation {
    reply: Suggestion,
    task: tokio::task::AbortHandle,
}

impl Drop for Generation {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub(in crate::app) struct Assistant {
    pub model_id: String,
    prompt: String,
    command: String,
    status: String,
    pending: Option<Generation>,
    execute: bool,
}

impl Assistant {
    pub fn new(model_id: String) -> Self {
        Self {
            model_id,
            ..Self::default()
        }
    }

    pub(super) fn poll_generation(&mut self) -> bool {
        let Some(generation) = &mut self.pending else {
            return false;
        };
        match generation.reply.try_recv() {
            Ok(Ok(command)) => {
                self.command = command;
                self.status.clear();
                self.pending = None;
                true
            }
            Ok(Err(error)) => {
                self.status = error.to_string();
                self.pending = None;
                false
            }
            Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                self.status = "模型请求已结束，请重试".into();
                self.pending = None;
                false
            }
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => false,
        }
    }

    pub(super) fn choose_model(
        &mut self,
        ui: &mut Ui,
        app: &TomatoApp,
        width: Option<f32>,
    ) -> bool {
        let changed = ai_models::picker(
            ui,
            &mut self.model_id,
            &app.settings,
            &app.model_catalogs,
            width,
        );
        if changed {
            self.cancel_generation();
            self.command.clear();
        }
        changed
    }

    pub(super) fn generating(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn cancel_generation(&mut self) {
        self.pending = None;
        self.status.clear();
    }

    pub(super) fn generate(
        &mut self,
        ctx: &egui::Context,
        app: &TomatoApp,
        prompt: String,
    ) -> bool {
        let (Some(model), Some(runtime)) = (
            ai_models::selected(&app.settings, &app.model_catalogs, &self.model_id),
            app.runtime.as_ref(),
        ) else {
            self.status = "请先在全局设置中配置模型".into();
            return false;
        };
        let (send, reply) = tokio::sync::oneshot::channel();
        let ctx = ctx.clone();
        let root = ctx.viewport_id();
        self.status.clear();
        self.command.clear();
        let task = runtime.spawn(async move {
            let result = Engine::default()
                .execute(Command::SuggestSshCommand {
                    settings: Box::new(model),
                    prompt,
                })
                .await
                .and_then(|output| match output {
                    Output::Text(command) => Ok(command),
                    _ => anyhow::bail!("模型响应类型错误"),
                });
            let _ = send.send(result);
            ctx.request_repaint_of(root);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
        self.pending = Some(Generation {
            reply,
            task: task.abort_handle(),
        });
        true
    }

    pub(super) fn edit_command(&mut self, ui: &mut Ui, bordered: bool) {
        let edit = TextEdit::multiline(&mut self.command)
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY)
            .desired_rows(if bordered { 2 } else { 1 })
            .return_key(None)
            .char_limit(command_line::MAX_BYTES);
        ui.add(if bordered {
            edit
        } else {
            edit.frame(egui::Frame::NONE)
        });
    }

    pub(super) fn confirm(&mut self, ui: &mut Ui, label: &str, ready: bool) -> egui::Response {
        let response = ui.add_enabled(
            ready && command_line::validate(&self.command).is_ok(),
            crate::theme::green_button(label),
        );
        self.execute = response.clicked();
        response
    }

    pub fn show(&mut self, ui: &mut Ui, app: &TomatoApp, tab: &str) {
        let generated = self.poll_generation();
        self.choose_model(ui, app, None);
        ui.add(
            TextEdit::multiline(&mut self.prompt)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .hint_text("例如：查看磁盘空间和挂载点")
                .char_limit(command_line::MAX_BYTES),
        );
        if self.generating() {
            if ui.button("取消生成").clicked() {
                self.cancel_generation();
            } else {
                ui.spinner();
            }
        } else if ui
            .add_enabled(
                !self.prompt.trim().is_empty(),
                egui::Button::new("生成命令"),
            )
            .clicked()
        {
            self.generate(ui.ctx(), app, self.prompt.clone());
        }
        if generated && let Some(diagnostic) = Diagnostic::from_command(&self.command) {
            let result = if ui.is_enabled() {
                app.send_session_diagnostic(tab, diagnostic)
                    .map(|()| "命令已发送，输出见 SSH 终端".into())
            } else {
                Err(anyhow::anyhow!("SSH 终端尚未就绪"))
            };
            self.finish_diagnostic(result);
        }
        if !self.command.is_empty() {
            ui.label("待执行命令");
            self.edit_command(ui, true);
            let send = self.confirm(ui, "在当前 SSH 会话执行", true);
            if generated {
                send.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
            }
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }

    pub(super) fn suggestion(&self) -> &str {
        &self.command
    }

    pub(super) fn status(&self) -> &str {
        &self.status
    }

    pub fn execution(&mut self) -> Option<&str> {
        std::mem::take(&mut self.execute).then_some(self.command.as_str())
    }

    pub fn sent(&mut self, result: anyhow::Result<String>) {
        self.status = match result {
            Ok(status) => {
                self.command.clear();
                status
            }
            Err(error) => error.to_string(),
        };
    }

    pub(super) fn finish_diagnostic(&mut self, result: anyhow::Result<String>) {
        self.command.clear();
        self.sent(result);
    }
}

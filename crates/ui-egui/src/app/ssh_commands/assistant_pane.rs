use super::super::{session_config::AI_MODEL_ID, *};
use super::{Assistant, assistant_chat::Chat, ssh_shell, ssh_terminal};
use tomato_services::terminal::command_line::Diagnostic;

const TOOLBAR_HEIGHT: f32 = 28.;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Layout {
    #[default]
    Side,
    Bottom,
}

#[derive(Debug, PartialEq, Eq, Hash)]
enum Target {
    Session(String),
    Broadcast,
}

pub(in crate::app) struct Pane {
    target: Target,
    layout: Layout,
    confirm: bool,
    direct_targets: Option<Vec<String>>,
    assistant: Assistant,
    chat: Chat,
}

enum Action {
    Keep,
    Configure,
}

impl Pane {
    fn new(target: Target, model: String, layout: Layout) -> Self {
        Self {
            target,
            layout,
            confirm: false,
            direct_targets: None,
            assistant: Assistant::new(model),
            chat: Chat::default(),
        }
    }

    fn visible(&self, app: &TomatoApp) -> bool {
        match &self.target {
            Target::Session(id) => {
                app.active.as_ref() == Some(id)
                    && app.tabs.iter().any(|tab| {
                        tab.id == *id && app.tab_filters.shows(tab) && ssh_terminal(tab).is_some()
                    })
            }
            Target::Broadcast => app.tab_filters.ssh_only() && app.has_ssh_broadcast_tabs(),
        }
    }

    pub(in crate::app) fn cancel_direct_execution(&mut self) {
        self.direct_targets = None;
    }

    fn layout_button(&mut self, ui: &mut Ui) {
        let (next, label) = match self.layout {
            Layout::Side => (Layout::Bottom, "切换为上下布局"),
            Layout::Bottom => (Layout::Side, "切换为左右布局"),
        };
        let (_, slot) = ui.allocate_space(egui::vec2(26., 24.));
        let response = ui.interact(
            slot,
            egui::Id::new("ssh-ai-layout-toggle"),
            egui::Sense::click(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
        });
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(slot, 0, crate::theme::TREE_HOVER);
        }
        let icon = egui::Rect::from_center_size(slot.center(), egui::vec2(16., 12.));
        let stroke = egui::Stroke::new(1., ui.visuals().text_color());
        ui.painter()
            .rect_stroke(icon, 0, stroke, egui::StrokeKind::Inside);
        match next {
            Layout::Side => ui.painter().vline(icon.center().x, icon.y_range(), stroke),
            Layout::Bottom => ui.painter().hline(icon.x_range(), icon.center().y, stroke),
        };
        if response.on_hover_text(label).clicked() {
            self.layout = next;
            ui.ctx().request_repaint();
        }
    }

    fn show(&mut self, ui: &mut Ui, app: &TomatoApp) -> Action {
        let panel = match self.layout {
            Layout::Side => {
                let width = ui.available_width();
                egui::Panel::right("ssh-ai-right")
                    .default_size(360.)
                    .size_range((width * 0.38).min(250.)..=(width * 0.74))
            }
            Layout::Bottom => {
                let height = ui.available_height();
                egui::Panel::bottom("ssh-ai-bottom")
                    .default_size(330.)
                    .size_range((height * 0.36).min(180.)..=(height * 0.74))
            }
        };
        panel
            .resizable(true)
            .frame(
                egui::Frame::NONE
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin {
                        bottom: 0,
                        ..egui::Margin::same(10)
                    }),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                self.content(ui, app)
            })
            .inner
    }

    fn toolbar(&mut self, ui: &mut Ui, app: &TomatoApp) -> bool {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), TOOLBAR_HEIGHT),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let configure = ui
                    .add(egui::Button::new("⚙").frame(false))
                    .on_hover_text("模型配置")
                    .clicked();
                let model_changed = ui
                    .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        self.layout_button(ui);
                        let width = ui.available_width().clamp(32., 240.);
                        self.assistant.choose_model(ui, app, Some(width))
                    })
                    .inner;
                if model_changed {
                    self.cancel_direct_execution();
                }
                configure
            },
        )
        .inner
    }

    fn content(&mut self, ui: &mut Ui, app: &TomatoApp) -> Action {
        let ready = app
            .tabs
            .iter()
            .filter(|tab| {
                (match &self.target {
                    Target::Session(id) => tab.id == *id,
                    Target::Broadcast => app.tab_filters.shows(tab),
                }) && ssh_shell(tab).is_some_and(|(session, _)| session.ssh_command_ready())
            })
            .collect::<Vec<_>>();

        let height = ui.available_height();
        let toolbar_height = TOOLBAR_HEIGHT + ui.spacing().item_spacing.y;
        let composer_height =
            (toolbar_height + ((height - toolbar_height) * 0.53).min(142.)).min(height);
        let scroll_to_latest =
            egui::Panel::bottom(ui.make_persistent_id((&self.target, "ssh-ai-composer")))
                .exact_size(composer_height)
                .resizable(false)
                .frame(
                    egui::Frame::NONE
                        .fill(Color32::WHITE)
                        .inner_margin(egui::Margin {
                            top: 4,
                            ..egui::Margin::symmetric(2, 0)
                        }),
                )
                .show(ui, |ui| {
                    if self.toolbar(ui, app) {
                        return None;
                    }
                    let confirm = self.confirm;
                    let started =
                        self.chat
                            .composer(ui, &mut self.assistant, app, &mut self.confirm);
                    if confirm != self.confirm {
                        self.cancel_direct_execution();
                    }
                    if started {
                        self.direct_targets = (!self.confirm && !ready.is_empty())
                            .then(|| ready.iter().map(|tab| tab.id.clone()).collect());
                    }
                    let generating = self.assistant.generating();
                    let generated = self.assistant.poll_generation();
                    if generating && !self.assistant.generating() {
                        ui.ctx().request_repaint();
                    }
                    if generated
                        && let Some(targets) = self.direct_targets.take()
                        && ui.is_enabled()
                        && !self.confirm
                        && !self.assistant.suggestion().is_empty()
                        && self.visible(app)
                    {
                        self.run_direct(app, &targets);
                    }
                    Some(generated || started)
                })
                .inner;
        let Some(scroll_to_latest) = scroll_to_latest else {
            return Action::Configure;
        };

        let label = match self.target {
            Target::Session(_) => "确认执行".into(),
            Target::Broadcast => format!("确认群发至 {} 个会话", ready.len()),
        };
        ui.push_id(&self.target, |ui| {
            self.chat.history(
                ui,
                &mut self.assistant,
                (&label, !ready.is_empty()),
                scroll_to_latest,
            );
        });
        if let Some(command) = self.assistant.execution() {
            let result = send_to_targets(ready.iter().map(|tab| tab.id.as_str()), |id| {
                app.send_session_command(id, command)
            });
            self.record_execution(result);
            ui.ctx().request_repaint();
        }
        Action::Keep
    }

    fn run_direct(&mut self, app: &TomatoApp, targets: &[String]) {
        let command = self.assistant.suggestion();
        let Some(diagnostic) = Diagnostic::from_command(command) else {
            return;
        };
        let result = send_to_targets(targets.iter().map(String::as_str), |id| {
            let (session, _) = app
                .tabs
                .iter()
                .find(|tab| tab.id == id)
                .and_then(ssh_shell)
                .ok_or_else(|| anyhow::anyhow!("SSH 会话已关闭或离开命令界面"))?;
            session.run_ssh_diagnostic(diagnostic.clone())
        });
        self.record_execution(result);
    }

    fn record_execution(&mut self, result: anyhow::Result<String>) {
        if result.is_ok() {
            self.chat
                .remember_command(self.assistant.suggestion().to_owned());
        }
        self.assistant.sent(result);
    }
}

fn send_to_targets<'a>(
    targets: impl IntoIterator<Item = &'a str>,
    send: impl Fn(&str) -> anyhow::Result<()>,
) -> anyhow::Result<String> {
    let (mut sent, mut failed) = (0, 0);
    let mut last_error = None;
    for target in targets {
        match send(target) {
            Ok(()) => sent += 1,
            Err(error) => {
                failed += 1;
                last_error = Some(error);
            }
        }
    }
    if sent == 0 {
        return Err(last_error.unwrap_or_else(|| anyhow::anyhow!("没有就绪的 SSH 会话")));
    }
    Ok(if failed == 0 {
        format!("已发送至 {sent} 个会话")
    } else {
        format!("已发送 {sent} 个，失败 {failed} 个")
    })
}

impl TomatoApp {
    pub(in crate::app) fn ssh_assistant_has_shared_footer(&self) -> bool {
        self.ssh_ai_pane.as_ref().is_some_and(|pane| {
            (pane.layout == Layout::Side || matches!(pane.target, Target::Session(_)))
                && pane.visible(self)
        })
    }

    pub(in crate::app) fn ssh_broadcast_ai_open(&self) -> bool {
        self.ssh_ai_pane
            .as_ref()
            .is_some_and(|pane| pane.target == Target::Broadcast)
    }

    pub(in crate::app) fn ssh_session_ai_open(&self, id: &str) -> bool {
        self.active.as_deref() == Some(id)
            && self
                .ssh_ai_pane
                .as_ref()
                .is_some_and(|pane| matches!(&pane.target, Target::Session(target) if target == id))
    }

    pub(in crate::app) fn toggle_ssh_assistant(&mut self, id: &str) {
        if self.ssh_session_ai_open(id) {
            self.ssh_ai_pane = None;
            self.context.request_repaint();
        } else {
            self.open_ssh_assistant(id);
        }
    }

    pub(super) fn has_ssh_broadcast_tabs(&self) -> bool {
        self.tabs
            .iter()
            .any(|tab| self.tab_filters.shows(tab) && ssh_terminal(tab).is_some())
    }

    pub(in crate::app) fn toggle_ssh_broadcast_ai(&mut self) {
        if self.section != 0 || !self.tab_filters.ssh_only() {
            return;
        }
        if self.ssh_broadcast_ai_open() {
            self.ssh_ai_pane = None;
        } else if self.has_ssh_broadcast_tabs() {
            self.show_ssh_ai(Target::Broadcast, String::new());
        }
        self.context.request_repaint();
    }
    pub(in crate::app) fn open_ssh_assistant(&mut self, id: &str) {
        let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id && tab.workspace_visible() && ssh_terminal(tab).is_some())
        else {
            return;
        };
        let Panel::Terminal { connection, .. } = &tab.panel else {
            return;
        };
        let model = connection.text(AI_MODEL_ID).to_owned();
        if !self.tab_filters.shows(tab) {
            self.tab_filters = Default::default();
        }
        self.switch_module(0);
        self.active = Some(id.into());
        self.show_ssh_ai(Target::Session(id.into()), model);
    }

    fn show_ssh_ai(&mut self, target: Target, model: String) {
        if self
            .ssh_ai_pane
            .as_ref()
            .is_some_and(|pane| pane.target == target)
        {
            return;
        }
        let layout = self
            .ssh_ai_pane
            .as_ref()
            .map_or(Layout::default(), |pane| pane.layout);
        self.ssh_ai_pane = Some(Box::new(Pane::new(target, model, layout)));
        self.context.request_repaint();
    }

    pub(in crate::app) fn ssh_assistant_panel(&mut self, ui: &mut Ui) {
        let Some(mut pane) = self.ssh_ai_pane.take() else {
            return;
        };
        if !pane.visible(self) {
            if let Target::Session(id) = &pane.target
                && self.tabs.iter().any(|tab| tab.id == *id)
            {
                pane.cancel_direct_execution();
                self.ssh_ai_pane = Some(pane);
            }
            return;
        }
        match pane.show(ui, self) {
            Action::Keep => self.ssh_ai_pane = Some(pane),
            Action::Configure => {
                self.ssh_ai_pane = Some(pane);
                self.switch_module(4);
                self.settings_page = super::super::settings::Page::Models;
            }
        }
    }
}

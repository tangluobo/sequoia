use super::*;
use tomato_services::terminal::{Terminal, command_line};

mod assistant;
mod assistant_chat;
mod assistant_pane;
pub(super) use assistant::Assistant;
pub(super) use assistant_pane::Pane as AssistantPane;

#[derive(Default)]
pub(super) struct Broadcast {
    input: String,
    status: String,
    pub(super) tiled: bool,
    composing: bool,
}

fn take_send_enter(ui: &Ui, input: &egui::Response, composing: &mut bool) -> bool {
    if !input.enabled() || !input.has_focus() {
        *composing = false;
        return false;
    }
    ui.input_mut(|input| {
        // Enter used to confirm an IME candidate is part of editing the draft.
        let mut entered = false;
        let was_composing = *composing;
        let mut composition_event = false;
        for event in &input.events {
            match event {
                egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                    *composing = !text.is_empty();
                    composition_event = true;
                }
                egui::Event::Ime(egui::ImeEvent::Commit(_)) => {
                    *composing = false;
                    composition_event = true;
                }
                _ => {}
            }
        }
        input.events.retain(|event| {
            if let egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
                && modifiers.is_none()
            {
                entered |= !repeat;
                false
            } else {
                true
            }
        });
        entered && !was_composing && !composition_event
    })
}

pub(super) fn ssh_terminal(tab: &Tab) -> Option<(&Terminal, &vt100::Screen)> {
    match &tab.panel {
        Panel::Terminal {
            connection,
            session,
            parser,
            view,
        } if connection.kind() == "SSH"
            && view
                .ssh
                .as_ref()
                .is_none_or(|view| view.standalone.is_none()) =>
        {
            Some((session, parser.screen()))
        }
        _ => None,
    }
}

fn ssh_shell(tab: &Tab) -> Option<(&Terminal, bool)> {
    let (session, screen) = ssh_terminal(tab)?;
    (!screen.alternate_screen()).then(|| (session, screen.bracketed_paste()))
}

impl TomatoApp {
    pub(super) fn ssh_broadcast_panel(&mut self, ui: &mut Ui) {
        egui::Panel::bottom("ssh-broadcast-panel")
            .exact_size(120.)
            .resizable(false)
            .show_separator_line(true)
            .frame(
                egui::Frame::NONE
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(12, 6)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8., 4.);
                let ready = self
                    .tabs
                    .iter()
                    .filter_map(ssh_shell)
                    .filter(|(session, _)| session.ssh_command_ready())
                    .count();
                let send = ui
                    .horizontal_top(|ui| {
                        let widgets = &mut ui.visuals_mut().widgets;
                        for style in [
                            &mut widgets.inactive,
                            &mut widgets.hovered,
                            &mut widgets.active,
                            &mut widgets.noninteractive,
                        ] {
                            style.corner_radius = egui::CornerRadius::ZERO;
                        }
                        let enter = egui::ScrollArea::vertical()
                            .max_width((ui.available_width() - 66.).max(20.))
                            .max_height(74.)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let input = ui.add(
                                    TextEdit::multiline(&mut self.ssh_broadcast.input)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(4)
                                        .hint_text("输入要广播的命令，回车发送，Shift+回车换行")
                                        .return_key(egui::KeyboardShortcut::new(
                                            egui::Modifiers::SHIFT,
                                            egui::Key::Enter,
                                        ))
                                        .char_limit(command_line::MAX_BYTES),
                                );
                                take_send_enter(ui, &input, &mut self.ssh_broadcast.composing)
                            })
                            .inner;
                        let can_send = ready > 0 && !self.ssh_broadcast.input.trim().is_empty();
                        let clicked = ui
                            .add_enabled(
                                can_send,
                                crate::theme::green_button("发送").corner_radius(0),
                            )
                            .clicked();
                        can_send && (clicked || enter)
                    })
                    .inner;
                if send {
                    self.send_broadcast();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let widgets = &mut ui.visuals_mut().widgets;
                    for style in [
                        &mut widgets.inactive,
                        &mut widgets.hovered,
                        &mut widgets.active,
                    ] {
                        style.corner_radius = egui::CornerRadius::ZERO;
                    }
                    ui.checkbox(&mut self.ssh_broadcast.tiled, "平铺 SSH 终端");
                    let ai_open = self.ssh_broadcast_ai_open();
                    let can_open_ai = ai_open || self.has_ssh_broadcast_tabs();
                    if ui
                        .add_enabled(can_open_ai, egui::Button::selectable(ai_open, "AI 群发"))
                        .clicked()
                    {
                        self.toggle_ssh_broadcast_ai();
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let mut status = format!("广播命令 · {ready} 个 SSH 终端就绪");
                        if !self.ssh_broadcast.status.is_empty() {
                            status.push_str("  ");
                            status.push_str(&self.ssh_broadcast.status);
                        }
                        ui.add(egui::Label::new(&status).truncate())
                            .on_hover_text(status);
                    });
                });
            });
    }

    fn send_broadcast(&mut self) {
        let batch = match command_line::Broadcast::parse(&self.ssh_broadcast.input) {
            Ok(batch) => batch,
            Err(error) => {
                self.ssh_broadcast.status = error.to_string();
                return;
            }
        };
        let (mut sent, mut failed) = (0, 0);
        for (session, bracketed) in self.tabs.iter().filter_map(ssh_shell) {
            if session.ssh_command_ready() {
                if session.send_ssh_broadcast(&batch, bracketed).is_ok() {
                    sent += 1;
                } else {
                    failed += 1;
                }
            }
        }
        self.ssh_broadcast.status = format!("已发送 {sent} 个，失败 {failed} 个");
        if sent > 0 {
            self.ssh_broadcast.input.clear();
        }
    }

    pub(super) fn send_session_command(&self, id: &str, command: &str) -> anyhow::Result<()> {
        let (session, bracketed) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .and_then(ssh_shell)
            .ok_or_else(|| anyhow::anyhow!("请先切回当前 SSH 会话的命令提示符"))?;
        session.send_ssh_command(command, bracketed)
    }

    fn send_session_diagnostic(
        &self,
        id: &str,
        diagnostic: command_line::Diagnostic,
    ) -> anyhow::Result<()> {
        let (session, _) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .and_then(ssh_shell)
            .ok_or_else(|| anyhow::anyhow!("请先切回当前 SSH 会话的命令提示符"))?;
        session.run_ssh_diagnostic(diagnostic)
    }
}

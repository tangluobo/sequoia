use super::super::*;
use super::{Assistant, take_send_enter};
use std::collections::VecDeque;
use tomato_services::terminal::command_line::MAX_BYTES;

const HISTORY_LIMIT: usize = 24;
const CHAT_BACKGROUND: Color32 = Color32::from_rgb(246, 247, 246);
const SENT_BUBBLE: Color32 = Color32::from_rgb(209, 241, 216);
const REPLY_BUBBLE: Color32 = Color32::from_rgb(225, 235, 247);

enum Message {
    Request(String),
    Command(String),
}

#[derive(Default)]
pub(super) struct Chat {
    input: String,
    composing: bool,
    history: VecDeque<Message>,
}

impl Chat {
    fn remember(&mut self, message: Message) {
        if self.history.len() == HISTORY_LIMIT {
            self.history.pop_front();
        }
        self.history.push_back(message);
    }

    pub(super) fn remember_command(&mut self, command: String) {
        if !command.is_empty() {
            self.remember(Message::Command(command));
        }
    }

    pub(super) fn composer(
        &mut self,
        ui: &mut Ui,
        assistant: &mut Assistant,
        app: &TomatoApp,
        confirm: &mut bool,
    ) -> bool {
        const BUTTON_HEIGHT: f32 = 26.;
        let input_id = ui.make_persistent_id("ssh-ai-chat-input");
        let mut editor = egui::Frame::new()
            .fill(ui.visuals().text_edit_bg_color())
            .stroke(ui.visuals().widgets.inactive.bg_stroke)
            .begin(ui);
        let editor_height =
            (editor.content_ui.available_height() - BUTTON_HEIGHT - ui.spacing().item_spacing.y)
                .max(0.);
        let input = ScrollArea::vertical()
            .id_salt("ssh-ai-prompt-scroll")
            .max_height(editor_height)
            .auto_shrink([false, false])
            .show(&mut editor.content_ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.input)
                        .id(input_id)
                        .desired_width(f32::INFINITY)
                        .desired_rows(1)
                        .min_size(egui::vec2(0., editor_height))
                        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(4, 2)))
                        .hint_text("输入需求")
                        .return_key(egui::KeyboardShortcut::new(
                            egui::Modifiers::SHIFT,
                            egui::Key::Enter,
                        ))
                        .char_limit(MAX_BYTES),
                )
            })
            .inner;
        let visuals = ui.style().interact(&input);
        editor.frame.corner_radius = visuals.corner_radius;
        editor.frame.stroke.color = if input.has_focus() {
            ui.visuals().selection.stroke.color
        } else {
            visuals.bg_stroke.color
        };
        editor.end(ui);

        let enter = take_send_enter(ui, &input, &mut self.composing);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let generating = assistant.generating();
            let valid = !self.input.trim().is_empty() && self.input.len() <= MAX_BYTES;
            let send = if generating {
                ui.add(egui::Button::new("取消生成").min_size(egui::vec2(72., BUTTON_HEIGHT)))
            } else {
                ui.add_enabled(
                    valid,
                    crate::theme::green_button("发送").min_size(egui::vec2(72., BUTTON_HEIGHT)),
                )
            };
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.checkbox(confirm, "命令确认")
                    .on_hover_text("勾选后只读命令也需确认");
            });
            if generating {
                if send.clicked() {
                    assistant.cancel_generation();
                }
                return false;
            }
            if valid && (send.clicked() || enter) {
                let previous = assistant.suggestion().to_owned();
                if assistant.generate(ui.ctx(), app, self.input.clone()) {
                    self.remember_command(previous);
                    let request = std::mem::take(&mut self.input);
                    self.remember(Message::Request(request));
                    input.request_focus();
                    return true;
                }
            }
            false
        })
        .inner
    }

    pub(super) fn history(
        &mut self,
        ui: &mut Ui,
        assistant: &mut Assistant,
        confirmation: (&str, bool),
        scroll_to_latest: bool,
    ) {
        let area = ui.available_rect_before_wrap();
        ui.set_clip_rect(ui.clip_rect().intersect(area));
        ui.painter().rect_filled(area, 0., CHAT_BACKGROUND);
        ScrollArea::vertical()
            .id_salt("ssh-ai-chat-history")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add_space(8.);
                for message in &self.history {
                    match message {
                        Message::Request(text) => bubble(ui, true, |ui| {
                            ui.add(egui::Label::new(text).wrap().selectable(true));
                        }),
                        Message::Command(command) => bubble(ui, false, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(command).monospace())
                                    .wrap()
                                    .selectable(true),
                            );
                        }),
                    };
                }
                if assistant.generating() {
                    bubble(ui, false, |ui| {
                        ui.spinner();
                    });
                } else if !assistant.suggestion().is_empty() {
                    bubble(ui, false, |ui| {
                        assistant.edit_command(ui, false);
                        assistant.confirm(ui, confirmation.0, confirmation.1);
                    });
                }
                if !assistant.status().is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(assistant.status())
                                .small()
                                .color(Color32::from_gray(96)),
                        );
                    });
                }
                if scroll_to_latest {
                    ui.scroll_to_cursor_animation(
                        Some(egui::Align::Max),
                        egui::style::ScrollAnimation::none(),
                    );
                }
                ui.add_space(8.);
            });
    }
}

fn bubble(ui: &mut Ui, outgoing: bool, add_contents: impl FnOnce(&mut Ui)) {
    let width = (ui.available_width() * 0.86).min(680.);
    let align = if outgoing {
        egui::Align::Max
    } else {
        egui::Align::Min
    };
    let fill = if outgoing { SENT_BUBBLE } else { REPLY_BUBBLE };
    ui.with_layout(egui::Layout::top_down(align), |ui| {
        egui::Frame::NONE
            .fill(fill)
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(9, 6))
            .show(ui, |ui| {
                ui.set_max_width((width - 18.).max(0.));
                add_contents(ui);
            });
    });
    ui.add_space(4.);
}

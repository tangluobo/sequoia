use super::{Draft, SettingsState, SshPage, TomatoApp, global_mode};
use egui::{Align, Align2, Color32, Frame, Layout, Margin, Rect, RichText, Stroke, Ui, vec2};

const CANVAS: Color32 = Color32::from_rgb(248, 250, 252);
const SIDEBAR: Color32 = Color32::from_rgb(241, 245, 249);
const BORDER: Color32 = Color32::from_rgb(220, 227, 235);
const INK: Color32 = Color32::from_rgb(30, 42, 57);
const ACCENT: Color32 = Color32::from_rgb(37, 95, 155);
const FIELD_WIDTH: f32 = 138.;

const PAGES: [(SshPage, &str, &str); 8] = [
    (SshPage::General, "常规", "常规设置"),
    (SshPage::Appearance, "配色与光标", "终端外观"),
    (SshPage::Emulation, "终端仿真", "终端仿真设置"),
    (SshPage::AntiIdle, "防空闲", "连接保活"),
    (SshPage::Keyboard, "键盘与粘贴", "按键与剪贴板"),
    (SshPage::Logon, "自动登录", "自动登录设置"),
    (SshPage::Environment, "环境变量", "SSH 环境变量"),
    (SshPage::Ai, "AI 助手", "SSH AI 助手"),
];

pub(super) fn window_size(draft: &Draft) -> [f32; 2] {
    if draft.ssh.is_some() {
        [720., 440.]
    } else {
        [454., if draft.rdp { 279. } else { 244. }]
    }
}

pub(super) fn show(ui: &mut Ui, draft: &mut Draft, app: &TomatoApp) -> Option<bool> {
    let global = &app.settings;
    ui.style_mut().override_font_id = Some(crate::native_dialog::font(ui.ctx(), 12.));
    ui.spacing_mut().item_spacing = vec2(10., 10.);
    ui.spacing_mut().interact_size.y = 28.;
    ui.spacing_mut().button_padding = vec2(10., 4.);

    let result = egui::Panel::bottom("session-config-footer")
        .exact_size(57.)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE.fill(Color32::WHITE))
        .show(ui, |ui| footer(ui, draft.error.as_deref()))
        .inner;

    let selected = if let Some(ssh) = &mut draft.ssh {
        egui::Panel::left("ssh-session-options")
            .exact_size(146.)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(SIDEBAR))
            .show(ui, |ui| navigation(ui, &mut ssh.page));
        ssh.page
    } else {
        SshPage::General
    };

    egui::CentralPanel::default()
        .frame(
            Frame::NONE
                .fill(CANVAS)
                .inner_margin(Margin::symmetric(22, 17)),
        )
        .show(ui, |ui| {
            let title = PAGES
                .iter()
                .find(|(page, _, _)| *page == selected)
                .unwrap()
                .2;
            ui.label(
                RichText::new(title)
                    .font(crate::native_dialog::font(ui.ctx(), 18.))
                    .color(INK),
            );
            ui.add_space(3.);
            egui::ScrollArea::vertical()
                .id_salt(("session-config-page", title))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    Frame::NONE
                        .fill(Color32::WHITE)
                        .stroke(Stroke::new(1., BORDER))
                        .corner_radius(7)
                        .inner_margin(Margin::symmetric(15, 13))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if let Some(ssh) = &mut draft.ssh
                                && selected != SshPage::General
                            {
                                ssh.page(ui, app, &draft.tab);
                            } else {
                                general(ui, draft, global);
                            }
                        });
                });
        });
    result
}

fn navigation(ui: &mut Ui, selected: &mut SshPage) {
    let bounds = ui.max_rect();
    ui.painter().vline(
        bounds.right() - 0.5,
        bounds.y_range(),
        Stroke::new(1., BORDER),
    );
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(bounds.shrink2(vec2(10., 16.))),
        |ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            let font = crate::native_dialog::font(ui.ctx(), 12.);
            let hover = crate::item_hover::ItemHover::new(ui, false);
            for (page, label, _) in PAGES {
                let (row, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 33.), egui::Sense::click());
                if response.clicked() {
                    response.request_focus();
                    *selected = page;
                }
                let active = *selected == page;
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        active,
                        label,
                    )
                });
                let fill = if active {
                    crate::theme::TREE_SELECTED
                } else if hover.is_over(&response) || response.has_focus() {
                    crate::theme::TREE_HOVER
                } else {
                    Color32::TRANSPARENT
                };
                let painter = ui.painter();
                painter.rect_filled(row, 5, fill);
                if active {
                    painter.rect_filled(
                        Rect::from_center_size(row.left_center() + vec2(3., 0.), vec2(2., 17.)),
                        1,
                        ACCENT,
                    );
                }
                if response.has_focus() {
                    painter.rect_stroke(
                        row.shrink(0.5),
                        5,
                        Stroke::new(1., ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
                painter.text(
                    row.left_center() + vec2(14., 0.),
                    Align2::LEFT_CENTER,
                    label,
                    font.clone(),
                    INK,
                );
            }
        },
    );
}

fn footer(ui: &mut Ui, error: Option<&str>) -> Option<bool> {
    let bounds = ui.max_rect();
    ui.painter().hline(
        bounds.x_range(),
        bounds.top() + 0.5,
        Stroke::new(1., BORDER),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(bounds.shrink2(vec2(18., 0.)))
            .layout(Layout::right_to_left(Align::Center)),
        |ui| {
            let confirm = ui
                .scope(|ui| {
                    let widgets = &mut ui.visuals_mut().widgets;
                    for (style, color) in [
                        (&mut widgets.inactive, ACCENT),
                        (&mut widgets.hovered, Color32::from_rgb(30, 80, 136)),
                        (&mut widgets.active, Color32::from_rgb(26, 69, 121)),
                    ] {
                        style.bg_fill = color;
                        style.weak_bg_fill = color;
                        style.bg_stroke = Stroke::new(1., color);
                    }
                    ui.add_sized(
                        [82., 32.],
                        egui::Button::new(RichText::new("确定").color(Color32::WHITE))
                            .corner_radius(5),
                    )
                    .clicked()
                })
                .inner;
            let cancel = ui
                .add_sized([76., 32.], egui::Button::new("取消").corner_radius(5))
                .clicked();
            if let Some(error) = error {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let message = RichText::new(error.lines().next().unwrap_or_default())
                        .color(Color32::from_rgb(156, 46, 39));
                    ui.add(egui::Label::new(message).truncate())
                        .on_hover_text(error);
                });
            }
            if confirm {
                Some(true)
            } else if cancel {
                Some(false)
            } else {
                None
            }
        },
    )
    .inner
}

fn general(ui: &mut Ui, draft: &mut Draft, global: &SettingsState) {
    egui::Grid::new("session-settings")
        .num_columns(3)
        .min_row_height(31.)
        .spacing([15., 9.])
        .show(ui, |ui| {
            ui.label("回滚行数:");
            ui.add_enabled_ui(!draft.inherited[0], |ui| {
                let id = draft.editor.prepare(ui, "scrollback");
                ui.add_sized(
                    [FIELD_WIDTH, 28.],
                    egui::TextEdit::singleline(&mut draft.scrollback).id(id),
                );
            });
            if ui
                .checkbox(&mut draft.inherited[0], "使用全局配置")
                .changed()
            {
                draft.scrollback = global.scrollback_lines.to_string();
            }
            ui.end_row();

            ui.label("默认文件视图:");
            ui.add_enabled_ui(!draft.inherited[1], |ui| {
                mode_combo(
                    ui,
                    "file-mode",
                    &mut draft.file_mode,
                    &[
                        ("ICON", "图标视图"),
                        ("LIST", "详细列表"),
                        ("COLUMN", "多列列表"),
                    ],
                );
            });
            if ui
                .checkbox(&mut draft.inherited[1], "使用全局配置")
                .changed()
            {
                draft
                    .file_mode
                    .clone_from(&global.ssh_default_file_view_mode);
            }
            ui.end_row();

            if draft.rdp {
                ui.label("打开方式:");
                ui.add_enabled_ui(!draft.inherited[2], |ui| {
                    mode_combo(
                        ui,
                        "rdp-mode",
                        &mut draft.mode,
                        &[("WINDOW", "独立窗口"), ("TAB", "连接标签页")],
                    );
                });
                if ui
                    .checkbox(&mut draft.inherited[2], "使用全局配置")
                    .changed()
                {
                    draft.mode = if global_mode(global).eq_ignore_ascii_case("TAB") {
                        "TAB"
                    } else {
                        "WINDOW"
                    }
                    .into();
                }
                ui.end_row();
            }
        });
}

fn mode_combo(ui: &mut Ui, id: &str, value: &mut String, choices: &[(&str, &str)]) {
    let label = choices
        .iter()
        .find(|(key, _)| *key == value)
        .map(|(_, label)| *label)
        .unwrap_or(choices[0].1);
    egui::ComboBox::from_id_salt(id)
        .width(FIELD_WIDTH)
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (key, label) in choices {
                ui.selectable_value(value, (*key).into(), *label);
            }
        });
}

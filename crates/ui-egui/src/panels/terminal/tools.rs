use super::*;
use crate::tabs::ssh::{Dialog, Form, Workspace};
use tomato_services::terminal::ssh::{
    tools::{ManagementAction, Operation, Section, management},
    zmodem::{Choice, TransferState},
};

mod columns;
mod dialogs;
mod files;
mod inspect;
pub(super) mod local_ports;
mod monitor;
mod ports;
mod storage;
mod table;
mod transfer;
pub(super) use transfer::choose as choose_transfer;
const TOOLBAR_SECTIONS: [Section; 4] = [
    Section::Monitor,
    Section::Files,
    Section::Ports,
    Section::Docker,
];
pub(super) const TOOL_BUTTON_WIDTH: f32 = 28.;
pub(super) const TOOLBAR_WIDTH: f32 = TOOLBAR_SECTIONS.len() as f32 * TOOL_BUTTON_WIDTH;
pub(crate) const AI_BUTTON_WIDTH: f32 = 32.;

pub(crate) fn ai_button(ui: &Ui, rect: egui::Rect, selected: bool) -> bool {
    let response = ui.interact(rect, ui.make_persistent_id("ssh-ai"), egui::Sense::click());
    if selected || response.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, 0, crate::theme::TREE_SELECTED);
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 0, crate::theme::TREE_HOVER);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "AI",
        crate::theme::java_font(12.),
        Color32::from_rgb(35, 90, 147),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            "SSH AI 助手",
        )
    });
    response
        .on_hover_text(if selected {
            "关闭 SSH AI 助手"
        } else {
            "打开 SSH AI 助手"
        })
        .clicked()
}

pub(super) fn toolbar(
    ui: &mut Ui,
    bar: egui::Rect,
    workspace: &mut Workspace,
    icons: &mut crate::icons::Icons,
    enabled: bool,
) {
    for (i, section) in TOOLBAR_SECTIONS.into_iter().enumerate() {
        if tool_button(
            ui,
            bar_center(bar, i),
            section,
            icons,
            workspace.visible.contains(&section),
            enabled,
            (
                if section == Section::Docker {
                    "Docker"
                } else {
                    section.label()
                },
                egui::Sense::click(),
            ),
        ) {
            workspace.toggle(section);
        }
    }
}

fn bar_center(bar: egui::Rect, index: usize) -> egui::Pos2 {
    egui::pos2(
        bar.right() - TOOL_BUTTON_WIDTH / 2. - index as f32 * TOOL_BUTTON_WIDTH,
        bar.center().y,
    )
}

fn tool_button(
    ui: &mut Ui,
    center: egui::Pos2,
    section: Section,
    icons: &mut crate::icons::Icons,
    active: bool,
    enabled: bool,
    (label, sense): (&str, egui::Sense),
) -> bool {
    let rect = egui::Rect::from_center_size(center, egui::vec2(24., 20.));
    let response = ui
        .interact(rect, ui.make_persistent_id(("ssh-tool", section)), sense)
        .on_hover_text(label);
    if active || response.hovered() {
        ui.painter().rect_filled(rect, 3, Color32::from_gray(224));
    }
    let icon = if section == Section::Docker {
        "ssh:docker"
    } else {
        section.icon()
    };
    icons.paint(
        ui,
        icon,
        egui::Rect::from_center_size(center, egui::vec2(16., 16.)),
    );
    if !active {
        ui.painter().rect_filled(
            rect,
            0,
            Color32::from_white_alpha(if enabled { 90 } else { 160 }),
        );
    }
    enabled && response.clicked()
}
pub(super) fn render(
    ui: &mut Ui,
    rect: egui::Rect,
    workspace: &mut Workspace,
    connection: &tomato_core::Connection,
    icons: &mut crate::icons::Icons,
    error: Option<&str>,
) -> Option<Intent> {
    let mut intent = None;
    let file_page = workspace.standalone == Some(Section::Files);
    let footer_height = match workspace.standalone {
        Some(Section::Files) => 27.,
        Some(Section::Storage | Section::Ports) | None => 0.,
        Some(_) if workspace.inspector_id.is_some() => 0.,
        Some(_) => super::super::status::HEIGHT,
    };
    let content = if footer_height > 0. {
        egui::Rect::from_min_max(
            rect.min,
            egui::pos2(
                rect.right(),
                (rect.bottom() - footer_height).max(rect.top()),
            ),
        )
    } else {
        rect
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content));
    child.set_clip_rect(content.intersect(ui.clip_rect()));
    child.painter().rect_filled(rect, 0, Color32::WHITE);
    let external_toolbar = workspace.external_file_toolbar;
    if workspace.inspector_id.is_some() {
        inspect::render(&mut child, workspace, icons, error);
        return intent;
    }
    if workspace.standalone == Some(Section::Storage) {
        storage::render(&mut child, workspace, error);
        dialogs::render(&mut child, workspace);
        return intent;
    }
    if workspace.standalone == Some(Section::Ports) {
        intent = ports::render(&mut child, workspace, connection, icons, error);
        dialogs::render(&mut child, workspace);
        return intent;
    }
    if file_page && !external_toolbar && workspace.inspector_id.is_none() {
        intent = files::header(&mut child, workspace, connection, icons);
        workspace.external_file_toolbar = true;
    }
    egui::ScrollArea::vertical()
        .id_salt(("ssh-tools", &connection.id, workspace.standalone))
        .auto_shrink([false, false])
        .max_height(content.height())
        .show(&mut child, |ui| {
            let sections: Vec<_> = [
                Section::Files,
                Section::Monitor,
                Section::Ports,
                Section::Docker,
                Section::Storage,
                Section::Services,
            ]
            .into_iter()
            .filter(|s| workspace.visible.contains(s))
            .collect();
            for section in sections {
                ui.push_id(section, |ui| {
                    let panel_top = ui.cursor().min.y;
                    if section != Section::Files {
                        egui::Frame::new()
                            .fill(Color32::from_gray(245))
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(match section {
                                            Section::Files => "文件",
                                            Section::Monitor => "系统监控",
                                            Section::Ports => "端口监听",
                                            Section::Docker => "Docker 容器",
                                            Section::Storage => "存储",
                                            Section::Services => "服务",
                                            _ => "终端",
                                        })
                                        .strong()
                                        .size(12.)
                                        .color(Color32::from_gray(51)),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if section == Section::Monitor {
                                                let update = ui.label(
                                                    RichText::new("每1秒更新")
                                                        .size(10.)
                                                        .color(Color32::from_gray(136)),
                                                );
                                                let status = section_status(workspace, section);
                                                if !matches!(
                                                    status,
                                                    "就绪"
                                                        | "正在执行…"
                                                        | "正在读取…"
                                                        | "正在重连…"
                                                ) && !status.starts_with("共 ")
                                                {
                                                    update.on_hover_text(status);
                                                }
                                            } else {
                                                let (rect, response) = ui.allocate_exact_size(
                                                    egui::vec2(24., 20.),
                                                    egui::Sense::click(),
                                                );
                                                icons.paint(
                                                    ui,
                                                    "images/connect/refresh.png",
                                                    egui::Rect::from_center_size(
                                                        rect.center(),
                                                        egui::vec2(16., 16.),
                                                    ),
                                                );
                                                if response.on_hover_text("刷新").clicked() {
                                                    workspace
                                                        .panes
                                                        .entry(section)
                                                        .or_default()
                                                        .refresh = true;
                                                }
                                            }
                                        },
                                    );
                                });
                            });
                    }
                    match section {
                        Section::Files => {
                            if let Some(next) = files::render(ui, workspace, connection, icons) {
                                intent = Some(next);
                            }
                        }
                        Section::Monitor => monitor::render(ui, workspace),
                        _ => {
                            if let Some(next) = table::render(ui, workspace, section, connection) {
                                intent = Some(next);
                            }
                        }
                    }
                    if workspace.standalone.is_none()
                        && matches!(section, Section::Files | Section::Ports | Section::Docker)
                    {
                        ui.add_space((182. - (ui.cursor().min.y - panel_top)).max(0.));
                    }
                    if !file_page {
                        ui.separator();
                    }
                });
            }
        });
    workspace.external_file_toolbar = external_toolbar;
    if let Some(section) = workspace.standalone {
        let footer = egui::Rect::from_min_max(egui::pos2(rect.left(), content.bottom()), rect.max);
        if file_page {
            file_footer(ui, footer, workspace, connection, error);
        } else {
            super::super::status::paint(
                ui,
                footer,
                error.unwrap_or_else(|| section_status(workspace, section)),
                error.is_some(),
            );
        }
    }
    dialogs::render(ui, workspace);
    if std::mem::take(&mut workspace.reconnect_requested) {
        intent = Some(Intent::ReconnectTerminal);
    }
    intent
}

fn section_status(workspace: &Workspace, section: Section) -> &str {
    workspace
        .panes
        .get(&section)
        .map(|pane| pane.status.as_str())
        .filter(|status| !status.is_empty())
        .unwrap_or_else(|| {
            if workspace.busy(section) {
                "正在读取…"
            } else {
                "就绪"
            }
        })
}

pub(super) fn sidebar_status(workspace: &Workspace) -> String {
    TOOLBAR_SECTIONS
        .into_iter()
        .filter(|section| *section != Section::Monitor && workspace.visible.contains(section))
        .filter_map(|section| {
            let status = section_status(workspace, section);
            (!status.starts_with("共 ") && status != "就绪")
                .then(|| format!("{}：{status}", section.label()))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
#[test]
fn monitor_polling_does_not_replace_terminal_connection_details() {
    let mut workspace = Workspace::default();
    workspace.open(Section::Monitor);
    for status in ["正在执行…", "共 0 项", "监控采样失败"] {
        workspace.panes.get_mut(&Section::Monitor).unwrap().status = status.into();
        assert!(sidebar_status(&workspace).is_empty());
    }
    workspace.open(Section::Files);
    workspace.panes.get_mut(&Section::Files).unwrap().status = "文件已上传".into();
    assert!(sidebar_status(&workspace).ends_with("文件已上传"));
}
pub(crate) fn file_header(
    ui: &mut Ui,
    workspace: &mut Workspace,
    connection: &tomato_core::Connection,
    icons: &mut crate::icons::Icons,
) -> Option<Intent> {
    files::header(ui, workspace, connection, icons)
}
pub(crate) fn file_footer(
    ui: &mut Ui,
    footer: egui::Rect,
    workspace: &mut Workspace,
    connection: &tomato_core::Connection,
    error: Option<&str>,
) {
    super::super::status::background(ui, footer);
    let mut x = footer.left() + 10.;
    if matches!(connection.kind(), "FTP" | "SFTP") {
        let ready = workspace.file_status == tomato_services::terminal::Status::Ready;
        ui.painter().circle_filled(
            egui::pos2(x + 5., footer.center().y),
            5.,
            if ready {
                Color32::from_rgb(76, 175, 80)
            } else {
                Color32::GRAY
            },
        );
        x += 18.;
    }
    let upload = crate::panels::upload_ui::status(ui.ctx(), workspace);
    let error = error.or(match &workspace.file_status {
        Status::Failed(error) => Some(error.as_str()),
        _ => None,
    });
    let text = error
        .or(upload.as_deref())
        .unwrap_or_else(|| match &workspace.file_status {
            Status::Connecting => "连接中...",
            Status::Authentication { .. } => "等待认证",
            Status::Exited => "连接已断开",
            _ => section_status(workspace, Section::Files),
        });
    let text = if matches!(connection.kind(), "FTP" | "SFTP") {
        format!(
            "{text}   |   {} ({}@{}:{})",
            connection.name,
            connection.text("username"),
            connection.text("host"),
            connection.number("port")
        )
    } else {
        text.to_owned()
    };
    super::super::status::text(
        ui,
        egui::Rect::from_min_max(egui::pos2(x, footer.top()), footer.max - egui::vec2(8., 0.)),
        &text,
        error.is_some(),
    );
}
pub(crate) fn file_dialogs(ui: &mut Ui, workspace: &mut Workspace) {
    dialogs::render(ui, workspace);
}

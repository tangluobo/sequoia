use super::dialogs::confirm;
use super::*;
pub(super) mod grid;
mod menu;
mod selection;
pub(crate) fn selected(workspace: &Workspace, section: Section) -> Vec<Vec<String>> {
    workspace
        .panes
        .get(&section)
        .and_then(|p| {
            p.table.as_ref().map(|t| {
                p.selected
                    .iter()
                    .filter_map(|i| t.rows.get(*i).cloned())
                    .collect()
            })
        })
        .unwrap_or_default()
}

pub(crate) fn render(
    ui: &mut Ui,
    workspace: &mut Workspace,
    section: Section,
    connection: &tomato_core::Connection,
) -> Option<Intent> {
    if section == Section::Storage {
        super::storage::render(ui, workspace, None);
        return None;
    }
    let mut intent = None;
    let busy = workspace.busy(section);
    let bounded = workspace.standalone == Some(Section::Ports);
    let pane = workspace.panes.entry(section).or_default();
    if section == Section::Ports && ports::filter(ui, &mut pane.tcp, &mut pane.udp) {
        pane.selected.clear();
        pane.anchor = None;
        pane.status = "共 ".into();
    }
    let Some(data) = &pane.table else {
        return None;
    };
    let visible = if section == Section::Ports {
        let visible = ports::visible(&data.rows, pane.tcp, pane.udp);
        if pane.status.starts_with("共 ") {
            pane.status = ports::count(visible.len(), data.rows.len());
        }
        visible
    } else {
        (0..data.rows.len()).collect()
    };
    let (chosen, menu) = grid::render(
        ui,
        data,
        grid::State {
            selected: &mut pane.selected,
            anchor: &mut pane.anchor,
            widths: &mut pane.manager_widths,
        },
        &visible,
        busy,
        bounded,
        None,
    );
    if section == Section::Docker
        && let Some((row, "查看属性")) = menu
        && let Some(id) = data.rows.get(row).and_then(|row| row.first())
    {
        return Some(Intent::SshInspect {
            connection: connection.clone(),
            id: id.clone(),
        });
    }
    let mut action = menu.map(|(_, label)| label);
    if let Some(row) = chosen
        && section == Section::Docker
    {
        if row
            .get(3)
            .is_some_and(|s| s.to_ascii_lowercase().starts_with("up"))
        {
            action = Some("进入终端");
        } else {
            action = Some("启动");
        }
    }
    if let Some(action) = action {
        let rows = selected(workspace, section);
        let ids: Vec<_> = rows.iter().filter_map(|r| r.first().cloned()).collect();
        match action {
            "刷新" => workspace.panes.entry(section).or_default().refresh = true,
            "复制容器ID" => ui.ctx().copy_text(ids.join("\n")),
            "复制端口" => ui.ctx().copy_text(
                rows.iter()
                    .filter_map(|r| r.get(2).cloned())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "进入终端" | "查看实时日志" if section == Section::Docker => {
                if let Some(id) = ids.first()
                    && let Ok(command) =
                        management::container_terminal(id, action == "查看实时日志")
                {
                    intent = Some(Intent::SshCommand {
                        connection: connection.clone(),
                        command,
                        title: format!("{} - {}", action, id),
                    });
                }
            }
            "查看日志" if section == Section::Docker => {
                if let Some(id) = ids.first() {
                    workspace.enqueue(
                        section,
                        Operation::Manage(ManagementAction::DockerLogs(id.clone())),
                    );
                }
            }
            _ if section == Section::Docker => {
                let verb = match action {
                    "启动" => "start",
                    "停止" => "stop",
                    "重启" => "restart",
                    "删除" => "rm",
                    _ => "rm -f",
                };
                let op = Operation::Manage(ManagementAction::Docker {
                    action: verb.into(),
                    ids,
                });
                if verb.starts_with("rm") {
                    confirm(workspace, "确认删除容器", op);
                } else {
                    workspace.enqueue(section, op);
                }
            }
            "停止" if section == Section::Ports => {
                let pids = rows.iter().filter_map(|r| r.get(3)?.parse().ok()).collect();
                confirm(
                    workspace,
                    "确认停止所选进程",
                    Operation::Manage(ManagementAction::StopProcesses(pids)),
                );
            }
            "加入防火墙白名单" => {
                for row in rows {
                    if let Some(port) = row.get(2).and_then(|v| v.parse().ok()) {
                        workspace.enqueue(
                            section,
                            Operation::Manage(ManagementAction::AllowPort {
                                port,
                                udp: row[0].starts_with("udp"),
                            }),
                        );
                    }
                }
            }
            _ if section == Section::Services => {
                let verb = match action {
                    "启动" => "start",
                    "停止" => "stop",
                    "重启" => "restart",
                    "启用" => "enable",
                    "禁用" => "disable",
                    "状态" => "status",
                    _ => "logs",
                };
                for id in ids {
                    workspace.enqueue(
                        section,
                        Operation::Manage(ManagementAction::Service {
                            action: verb.into(),
                            name: id,
                        }),
                    );
                }
            }
            _ => {}
        }
    }
    intent
}

pub(crate) fn paint_columns(
    ui: &Ui,
    y: f32,
    mut x: f32,
    values: &[String],
    widths: &[f32],
    header: bool,
    leading_status: Option<(usize, Color32)>,
) {
    for (index, (value, width)) in values.iter().zip(widths).enumerate() {
        let rect = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(*width, 24.));
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let text_offset = if let Some((column, color)) = leading_status
            && column == index
        {
            painter.circle_filled(rect.left_center() + egui::vec2(8., 0.), 3., color);
            16.
        } else {
            5.
        };
        painter.text(
            if header {
                rect.center()
            } else {
                rect.left_center() + egui::vec2(text_offset, 0.)
            },
            if header {
                egui::Align2::CENTER_CENTER
            } else {
                egui::Align2::LEFT_CENTER
            },
            value,
            crate::theme::java_font(if header { 12. } else { 11. }),
            Color32::from_gray(51),
        );
        x += width;
    }
}

pub(crate) fn select(
    selected: &mut std::collections::BTreeSet<usize>,
    anchor: &mut Option<usize>,
    index: usize,
    modifiers: egui::Modifiers,
    secondary: bool,
) {
    if modifiers.shift {
        let start = anchor.unwrap_or(index);
        if !modifiers.ctrl {
            selected.clear();
        }
        selected.extend(start.min(index)..=start.max(index));
    } else if modifiers.ctrl && !secondary {
        if !selected.insert(index) {
            selected.remove(&index);
        }
        *anchor = Some(index);
    } else {
        if !secondary || !selected.contains(&index) {
            selected.clear();
        }
        selected.insert(index);
        *anchor = Some(index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton};
    use tomato_services::terminal::ssh::tools::Table;

    pub(super) fn table_context() -> egui::Context {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        let proportional = fonts.families[&egui::FontFamily::Proportional].clone();
        fonts
            .families
            .insert(egui::FontFamily::Name("java-ui".into()), proportional);
        ctx.set_fonts(fonts);
        ctx
    }

    #[test]
    fn inspecting_a_selected_container_uses_the_right_clicked_row() {
        let ctx = table_context();
        let connection = tomato_core::Connection::new("SSH");
        let mut workspace = Workspace::default();
        let pane = workspace.panes.entry(Section::Docker).or_default();
        pane.table = Some(Table {
            section: Section::Docker,
            columns: ["容器ID", "镜像", "名称", "状态"]
                .map(str::to_owned)
                .to_vec(),
            rows: [
                ["first-fixture", "alpine", "first-container", "Up"],
                ["second-fixture", "alpine", "second-container", "Exited"],
            ]
            .map(|row| row.map(str::to_owned).to_vec())
            .to_vec(),
            detail: String::new(),
        });
        pane.selected.extend([0, 1]);
        let mut frame = |events| {
            let mut intent = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(760., 520.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| intent = render(ui, &mut workspace, Section::Docker, &connection),
            );
            output.textures_delta.clear();
            (output, intent)
        };
        let find = |output: &egui::FullOutput, label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() / 2.)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let event = |pos, button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let row = find(&frame(vec![]).0, "second-container");
        frame(vec![
            Event::PointerMoved(row),
            event(row, PointerButton::Secondary, true),
        ]);
        frame(vec![event(row, PointerButton::Secondary, false)]);
        let entry = find(&frame(vec![]).0, "查看属性");
        frame(vec![
            Event::PointerMoved(entry),
            event(entry, PointerButton::Primary, true),
        ]);
        let (_, intent) = frame(vec![event(entry, PointerButton::Primary, false)]);
        assert!(matches!(intent, Some(Intent::SshInspect { id, .. }) if id == "second-fixture"));
        assert_eq!(workspace.panes[&Section::Docker].selected, [0, 1].into());
    }
}

//! Original standalone PortPanel keeps its header, protocol filter and footer fixed.
use super::*;
#[cfg(test)]
mod tests;
pub(super) fn render(
    ui: &mut Ui,
    workspace: &mut Workspace,
    connection: &tomato_core::Connection,
    icons: &mut crate::icons::Icons,
) -> Option<Intent> {
    panel(ui, icons, |child, refresh| {
        if !workspace.busy(Section::Ports) && refresh {
            workspace.panes.entry(Section::Ports).or_default().refresh = true;
        }
        let intent = table::render(child, workspace, Section::Ports, connection);
        let status = workspace
            .panes
            .get(&Section::Ports)
            .map_or("就绪", |p| p.status.as_str());
        (intent, status.to_owned())
    })
}

pub(super) fn panel<T>(
    ui: &mut Ui,
    icons: &mut crate::icons::Icons,
    body: impl FnOnce(&mut Ui, bool) -> (T, String),
) -> T {
    let bounds = ui.max_rect();
    let top = egui::Rect::from_min_size(bounds.min, egui::vec2(bounds.width(), 30.));
    let footer = egui::Rect::from_min_max(
        egui::pos2(bounds.left(), (bounds.bottom() - 18.).max(top.bottom())),
        bounds.max,
    );
    ui.painter().rect_filled(top, 0, Color32::from_gray(245));
    ui.painter().text(
        top.left_center() + egui::vec2(8., 0.),
        egui::Align2::LEFT_CENTER,
        "端口监听",
        crate::theme::java_font(12.),
        Color32::from_gray(51),
    );
    let refresh = egui::Rect::from_center_size(
        egui::pos2(top.right() - 16., top.center().y),
        egui::vec2(24., 24.),
    );
    let response = ui
        .interact(
            refresh,
            ui.make_persistent_id("ports-refresh"),
            egui::Sense::click(),
        )
        .on_hover_text("刷新");
    icons.paint(
        ui,
        "images/connect/refresh.png",
        egui::Rect::from_center_size(refresh.center(), egui::vec2(16., 16.)),
    );
    let content = egui::Rect::from_min_max(
        egui::pos2(bounds.left(), top.bottom()),
        egui::pos2(bounds.right(), footer.top()),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content));
    child.set_clip_rect(content.intersect(ui.clip_rect()));
    let (result, status) = body(&mut child, response.clicked());
    let summary = status.lines().next().unwrap_or_default();
    let status_width = ui
        .painter()
        .layout_no_wrap(
            summary.into(),
            crate::theme::java_font(10.),
            Color32::from_gray(136),
        )
        .size()
        .x
        + 16.;
    ui.painter().rect_filled(
        egui::Rect::from_min_size(
            footer.min,
            egui::vec2(status_width.min(footer.width()), footer.height()),
        ),
        0,
        Color32::from_gray(245),
    );
    ui.painter().with_clip_rect(footer).text(
        footer.left_center() + egui::vec2(8., 0.),
        egui::Align2::LEFT_CENTER,
        summary,
        crate::theme::java_font(10.),
        Color32::from_gray(136),
    );
    if summary.len() != status.len() || status_width > footer.width() {
        ui.interact(
            footer,
            ui.make_persistent_id("ports-status"),
            egui::Sense::hover(),
        )
        .on_hover_text(status);
    }
    result
}

pub(super) fn filter(ui: &mut Ui, tcp: &mut bool, udp: &mut bool) -> bool {
    ui.spacing_mut().item_spacing.y = 0.;
    egui::Frame::new()
        .fill(Color32::from_gray(250))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            ui.spacing_mut().interact_size.y = 17.;
            ui.style_mut().override_font_id = Some(crate::theme::java_font(11.));
            ui.horizontal(|ui| {
                ui.label("协议:");
                let tcp = ui.checkbox(tcp, "TCP").changed();
                let udp = ui.checkbox(udp, "UDP").changed();
                tcp || udp
            })
            .inner
        })
        .inner
}

pub(super) fn visible(rows: &[Vec<String>], tcp: bool, udp: bool) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| {
            row.first().is_some_and(|protocol| {
                (tcp && protocol.starts_with("tcp")) || (udp && protocol.starts_with("udp"))
            })
        })
        .map(|(i, _)| i)
        .collect()
}

pub(super) fn count(visible: usize, total: usize) -> String {
    format!("共 {visible} 个监听端口（总计 {total}）")
}

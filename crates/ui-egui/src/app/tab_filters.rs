use super::{Panel, Tab};
use crate::{icons, theme};
use egui::{Rect, Sense, Ui, pos2, vec2};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Filters {
    ssh: bool,
    database: bool,
}

impl Filters {
    pub(super) fn is_active(&self) -> bool {
        self.ssh || self.database
    }

    pub(super) fn ssh_only(&self) -> bool {
        self.ssh && !self.database
    }

    pub(super) fn shows(&self, tab: &Tab) -> bool {
        tab.workspace_visible()
            && (!self.is_active()
                || match &tab.panel {
                    Panel::Terminal { connection, .. } => self.ssh && connection.kind() == "SSH",
                    Panel::Sql { .. } | Panel::Mongo { .. } | Panel::Redis { .. } => self.database,
                    _ => false,
                })
    }

    pub(super) fn show(
        &mut self,
        ui: &Ui,
        header: Rect,
        caption_start: f32,
        icons: &mut icons::Icons,
    ) -> f32 {
        let height = header.height();
        let available = caption_start - header.left();
        // A wide sidebar can reduce the title bar to its minimum width.
        // Leave room to drag the window before the caption buttons.
        let width = height.min((available - 32.0) * 0.5);
        if width <= 4.0 {
            return header.left();
        }
        let icon_size = 32.0_f32.min(width - 4.0);
        let buttons = [
            (0.0, "SSH", icons::connection("SSH"), &mut self.ssh),
            (
                width,
                "数据库",
                "images/connect/database.png",
                &mut self.database,
            ),
        ]
        .map(|(offset, label, icon, selected)| {
            let rect = Rect::from_min_size(
                pos2(header.left() + offset, header.top()),
                vec2(width, height),
            );
            let response = ui.interact(
                rect,
                ui.make_persistent_id(("tab-filter", label)),
                Sense::click(),
            );
            if response.clicked() {
                *selected = !*selected;
            }
            let fill = if *selected || response.is_pointer_button_down_on() {
                Some(theme::TREE_SELECTED)
            } else if response.hovered() || response.has_focus() {
                Some(theme::TREE_HOVER)
            } else {
                None
            };
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    ui.is_enabled(),
                    *selected,
                    label,
                )
            });
            response.on_hover_text(format!("筛选 {label} 标签页"));
            (rect, icon, fill)
        });

        let [(left, _, left_fill), (right, _, right_fill)] = buttons;
        if let Some(fill) = left_fill
            && right_fill == Some(fill)
        {
            ui.painter().rect_filled(left.union(right), 0, fill);
        } else {
            for (rect, _, fill) in buttons {
                if let Some(fill) = fill {
                    ui.painter().rect_filled(rect, 0, fill);
                }
            }
        }
        for (rect, icon, _) in buttons {
            icons.paint(
                ui,
                icon,
                Rect::from_center_size(rect.center(), vec2(icon_size, icon_size)),
            );
        }
        header.left() + 2.0 * width
    }
}

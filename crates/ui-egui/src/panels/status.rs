use super::*;

pub(super) const HEIGHT: f32 = 23.;

pub(super) fn bottom(ui: &mut Ui, message: &str, error: bool) {
    egui::Panel::bottom(ui.id().with("tab-status"))
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| paint(ui, ui.max_rect(), message, error));
}

pub(super) fn paint(ui: &Ui, rect: egui::Rect, message: &str, error: bool) {
    background(ui, rect);
    text(ui, rect.shrink2(egui::vec2(8., 0.)), message, error);
}

pub(super) fn background(ui: &Ui, rect: egui::Rect) {
    ui.painter().rect_filled(rect, 0., Color32::from_gray(248));
    ui.painter().hline(
        rect.x_range(),
        rect.top(),
        egui::Stroke::new(1., Color32::from_gray(221)),
    );
}

pub(super) fn text(ui: &Ui, rect: egui::Rect, message: &str, error: bool) {
    let rect = rect.intersect(ui.clip_rect());
    if !rect.is_positive() || message.is_empty() {
        return;
    }
    let summary = message.lines().next().unwrap_or_default();
    let color = if error {
        Color32::from_rgb(180, 70, 40)
    } else {
        Color32::from_gray(51)
    };
    let galley = egui::WidgetText::from(RichText::new(summary).size(11.).color(color)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        rect.width(),
        egui::FontSelection::Default,
    );
    ui.painter().with_clip_rect(rect).galley(
        egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.),
        galley,
        color,
    );
    ui.interact(rect, ui.id().with("status-detail"), egui::Sense::hover())
        .on_hover_text(message);
}

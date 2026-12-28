//! Metric labels sit above a shared-width chart canvas.
use super::*;
pub(crate) fn render(ui: &mut Ui, workspace: &mut Workspace) {
    let colors = [
        Color32::from_rgb(255, 107, 107),
        Color32::from_rgb(78, 205, 196),
        Color32::from_rgb(69, 183, 209),
        Color32::from_rgb(150, 206, 180),
        Color32::from_rgb(155, 89, 182),
        Color32::from_rgb(231, 76, 60),
    ];
    let metrics = workspace.metrics;
    let row_height = (workspace.monitor_height / 4. - 12.).max(60.);
    for (chart, title) in ["CPU", "内存", "网络", "磁盘IO"].into_iter().enumerate() {
        let label = if workspace.history.is_empty() {
            if chart < 2 { "--%".into() } else { "--".into() }
        } else {
            match chart {
                0 | 1 => format!("{:.1}%", metrics[chart]),
                2 => format!("↓{}/s ↑{}/s", rate(metrics[2]), rate(metrics[3])),
                _ => format!("↓{}/s ↑{}/s", rate(metrics[4]), rate(metrics[5])),
            }
        };
        let rect = metric_row(ui, row_height, title, &label, ("monitor-value", chart));
        if rect.width() >= 65. && ui.is_rect_visible(rect) && !workspace.history.is_empty() {
            paint_chart(ui, workspace, rect, chart, &colors);
        }
    }
    for (index, sample) in workspace.gpu.samples.iter().enumerate() {
        let title = if workspace.gpu.samples.len() == 1 {
            "GPU".into()
        } else {
            format!("GPU {}", index + 1)
        };
        let utilization = sample
            .utilization
            .map_or("--%".into(), |value| format!("{value}%"));
        let total = sample.total_vram.map_or("--".into(), vram);
        let used = sample.used_vram.map_or("--".into(), vram);
        let temperature = sample
            .temperature
            .map_or("--".into(), |value| format!("{value:.0} °C"));
        let label = format!(
            "{utilization}  显存 {used} / {total}  {temperature}  {}",
            sample.name
        );
        let rect = metric_row(
            ui,
            row_height,
            &title,
            &label,
            ("gpu-value", &sample.address),
        );
        if rect.width() >= 65.
            && ui.is_rect_visible(rect)
            && let Some(series) = workspace.gpu.history.get(&sample.address)
            && let (Some(&(start, _)), Some(&(end, _))) = (series.front(), series.back())
            && series.iter().any(|(_, value)| value.is_some())
        {
            let range = (start, end);
            let (painter, plot) = chart_grid(ui, rect, range);
            paint_series(
                &painter,
                plot,
                range,
                series
                    .iter()
                    .map(|(time, value)| (*time, value.map(f32::from))),
                Color32::from_rgb(126, 95, 192),
            );
        }
    }
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.), egui::Sense::drag());
    ui.painter().rect_filled(rect, 0, Color32::from_gray(229));
    if response.dragged() {
        workspace.monitor_height =
            (workspace.monitor_height + response.drag_delta().y).clamp(200., 800.);
    }
}
fn metric_row(
    ui: &mut Ui,
    height: f32,
    title: &str,
    label: &str,
    id: impl egui::AsIdSalt,
) -> egui::Rect {
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let left = (row.left() + 8.).min(row.right());
    let width = (row.right() - left - 8.).clamp(0., 400.);
    let painter = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
    let title_rect = painter.text(
        egui::pos2(left, row.top() + 9.),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(11.),
        Color32::from_gray(102),
    );
    let label_left = (title_rect.right() + 8.).min(row.right());
    let header = egui::Rect::from_min_max(
        egui::pos2(label_left, row.top()),
        egui::pos2((row.right() - 8.).max(label_left), row.top() + 18.),
    );
    if header.width() > 0. {
        let mut text = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id)
                .max_rect(header)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        text.set_clip_rect(header.intersect(ui.clip_rect()));
        text.add(egui::Label::new(RichText::new(label).strong().size(11.)).truncate())
            .on_hover_text(label);
    }
    ui.add_space(4.);
    egui::Rect::from_min_size(
        egui::pos2(left, row.top() + 20.),
        egui::vec2(width, (height - 20.).min(80.)),
    )
}

fn paint_chart(
    ui: &Ui,
    workspace: &Workspace,
    rect: egui::Rect,
    chart: usize,
    colors: &[Color32; 6],
) {
    let range = time_range(workspace);
    let (painter, plot) = chart_grid(ui, rect, range);
    let indices: &[usize] = match chart {
        0 => &[0],
        1 => &[1],
        2 => &[2, 3],
        _ => &[4, 5],
    };
    for &index in indices {
        paint_series(
            &painter,
            plot,
            range,
            workspace
                .history
                .iter()
                .map(|sample| (sample.timestamp, Some(sample.values[index]))),
            colors[index],
        );
    }
}

fn chart_grid(ui: &Ui, rect: egui::Rect, (start, end): (f64, f64)) -> (egui::Painter, egui::Rect) {
    let plot = egui::Rect::from_min_max(
        rect.min + egui::vec2(35., 2.),
        rect.max - egui::vec2(4., 22.),
    );
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let stamp_width = painter
        .layout_no_wrap(
            "00:00".into(),
            egui::FontId::proportional(9.),
            Color32::from_gray(136),
        )
        .size()
        .x;
    let stride = if plot.width() >= 4. * (stamp_width + 8.) {
        1
    } else if plot.width() >= 2. * (stamp_width + 8.) {
        2
    } else {
        4
    };
    for i in 0..=4 {
        let y = plot.top() + plot.height() * i as f32 / 4.;
        painter.hline(
            plot.left()..=rect.right() - 2.,
            y,
            egui::Stroke::new(0.5, Color32::from_gray(224)),
        );
        painter.text(
            egui::pos2(plot.left() - 4., y),
            egui::Align2::RIGHT_CENTER,
            format!("{}%", 100 - i * 25),
            egui::FontId::proportional(9.),
            Color32::from_gray(136),
        );
        let x = plot.left() + plot.width() * i as f32 / 4.;
        painter.vline(
            x,
            plot.top()..=rect.bottom() - 20.,
            egui::Stroke::new(0.5, Color32::from_gray(224)),
        );
        if i % stride == 0 {
            let timestamp = (start + (end - start) * i as f64 / 4.) as u64;
            let galley = painter.layout_no_wrap(
                format!("{:02}:{:02}", timestamp / 60 % 60, timestamp % 60),
                egui::FontId::proportional(9.),
                Color32::from_gray(136),
            );
            let half = galley.size().x / 2.;
            let center = x.clamp(rect.left() + half + 1., rect.right() - half - 1.);
            painter.galley(
                egui::pos2(center - half, rect.bottom() - 4. - galley.size().y),
                galley,
                Color32::from_gray(136),
            );
        }
    }
    painter.vline(
        plot.left(),
        plot.top()..=rect.bottom() - 20.,
        egui::Stroke::new(1., Color32::from_gray(204)),
    );
    painter.hline(
        plot.left()..=rect.right() - 2.,
        rect.bottom() - 20.,
        egui::Stroke::new(1., Color32::from_gray(204)),
    );
    (painter, plot)
}

fn paint_series(
    painter: &egui::Painter,
    plot: egui::Rect,
    (start, end): (f64, f64),
    samples: impl Iterator<Item = (f64, Option<f32>)>,
    color: Color32,
) {
    let mut points = Vec::new();
    let stroke = egui::Stroke::new(2., color);
    for (time, value) in samples {
        let Some(value) = value else {
            if points.len() > 1 {
                painter.add(egui::Shape::line(std::mem::take(&mut points), stroke));
            } else {
                points.clear();
            }
            continue;
        };
        let x = if end > start {
            ((time - start) / (end - start)).clamp(0., 1.) as f32
        } else {
            0.
        };
        points.push(egui::pos2(
            plot.left() + plot.width() * x,
            plot.bottom() - plot.height() * value.clamp(0., 100.) / 100.,
        ));
    }
    if let Some(&last) = points.last() {
        painter.circle_filled(last, 3., color);
    }
    if points.len() > 1 {
        painter.add(egui::Shape::line(points, stroke));
    }
}
fn time_range(workspace: &Workspace) -> (f64, f64) {
    let start = workspace
        .history
        .front()
        .map_or(0., |sample| sample.timestamp);
    let end = workspace
        .history
        .back()
        .map_or(start, |sample| sample.timestamp);
    (start, end)
}

fn rate(bytes: f32) -> String {
    if bytes < 1024. {
        format!("{} B", bytes as u64)
    } else if bytes < 1_048_576. {
        format!("{:.1} KB", bytes / 1024.)
    } else {
        format!("{:.1} MB", bytes / 1_048_576.)
    }
}

fn vram(bytes: u64) -> String {
    let mib = bytes as f64 / 1_048_576.;
    if mib < 1024. {
        format!("{mib:.0} MiB")
    } else {
        format!("{:.1} GiB", mib / 1024.)
    }
}

#[cfg(test)]
mod tests;

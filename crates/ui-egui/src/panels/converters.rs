use super::*;
use crate::{icons::Icons, tabs::converter::ImageFormat};
pub(super) fn render(
    ui: &mut Ui,
    tool: &mut ToolState,
    busy: bool,
    icons: &mut Icons,
) -> Option<Intent> {
    let dataset = tool.kind == "dataset_converter";
    let state = tool.converter.get_or_insert_with(Default::default);
    super::tools::header(
        ui,
        icons,
        &tool.kind,
        if dataset {
            "数据集格式转换"
        } else {
            "图片格式转换"
        },
        if dataset {
            "PASCAL VOC → COCO"
        } else {
            "SVG → PNG / CDR → AI"
        },
    );
    let mut intent = None;
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 25,
            right: 25,
            top: 20,
            bottom: 25,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 20.;
            section(ui, "转换类型", |ui| {
                if !dataset {
                    ui.add_enabled_ui(!busy && !state.running(), |ui| {
                        ui.spacing_mut().interact_size.y = 41.;
                        let previous = state.format;
                        egui::ComboBox::from_id_salt("image-conversion-type")
                            .width(ui.available_width())
                            .selected_text(state.format.label())
                            .show_ui(ui, |ui| {
                                for format in [ImageFormat::SvgToPng, ImageFormat::CdrToAi] {
                                    ui.selectable_value(&mut state.format, format, format.label());
                                }
                            });
                        if previous != state.format {
                            state.status.clear();
                            state.details.clear();
                            state.error = false;
                        }
                    });
                    return;
                }
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 41.),
                    egui::Sense::hover(),
                );
                ui.painter().rect(
                    rect,
                    4,
                    Color32::from_rgb(248, 249, 250),
                    egui::Stroke::new(1., Color32::from_gray(224)),
                    egui::StrokeKind::Inside,
                );
                super::tools::place_left(
                    ui,
                    rect.shrink2(egui::vec2(16., 11.)),
                    egui::Label::new(
                        RichText::new("PASCAL VOC (XML) → COCO (JSON)")
                            .size(14.)
                            .color(Color32::from_gray(85)),
                    ),
                );
            });
            let input = state.format.input();
            let output = state.format.output();
            section(
                ui,
                if dataset {
                    "源数据集目录"
                } else {
                    "选择源文件/目录"
                },
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        let width =
                            (ui.available_width() - if dataset { 66. } else { 158. }).max(40.);
                        let source_hint = format!("选择 {input} 文件或目录");
                        let response = ui.add_sized(
                            [width, 32.],
                            edit(
                                &mut tool.source,
                                if dataset {
                                    "选择包含 VOC XML 标注文件的目录"
                                } else {
                                    &source_hint
                                },
                            ),
                        );
                        if state.focus_source && ui.is_enabled() {
                            response.request_focus();
                            let mut edit_state =
                                TextEdit::load_state(ui.ctx(), response.id).unwrap_or_default();
                            edit_state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(0),
                                    egui::text::CCursor::new(tool.source.chars().count()),
                                )));
                            TextEdit::store_state(ui.ctx(), response.id, edit_state);
                            state.focus_source = false;
                        }
                        if !dataset
                            && ui.add_sized([84., 31.], button("选择文件", 13.)).clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title(format!("选择 {input} 文件"))
                                .add_filter(format!("{input} 文件"), &[input.to_ascii_lowercase()])
                                .pick_file()
                        {
                            tool.source = path.display().to_string();
                        }
                        if ui.add_sized([58., 31.], button("浏览", 13.)).clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title(if dataset {
                                    "选择源数据集目录".to_owned()
                                } else {
                                    format!("选择 {input} 文件目录")
                                })
                                .pick_folder()
                        {
                            tool.source = path.display().to_string();
                        }
                    });
                },
            );
            section(
                ui,
                if dataset {
                    "目标数据集目录"
                } else {
                    "输出目录"
                },
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        let output_hint = format!("选择 {output} 输出目录");
                        ui.add_sized(
                            [(ui.available_width() - 66.).max(40.), 32.],
                            edit(
                                &mut tool.destination,
                                if dataset {
                                    "选择 COCO JSON 输出目录"
                                } else {
                                    &output_hint
                                },
                            ),
                        );
                        if ui.add_sized([58., 31.], button("浏览", 13.)).clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title(if dataset {
                                    "选择目标数据集目录"
                                } else {
                                    "选择输出目录"
                                })
                                .pick_folder()
                        {
                            tool.destination = path.display().to_string();
                        }
                    });
                },
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 15.;
                if ui
                    .add_enabled(
                        !busy && !state.running(),
                        button("开始转换", 14.).min_size(egui::vec2(116., 36.)),
                    )
                    .clicked()
                {
                    intent = state
                        .start(dataset, &tool.source, &tool.destination)
                        .map(Intent::command);
                }
            });
            if !dataset && state.format == ImageFormat::CdrToAi {
                ui.label(RichText::new("导出 Illustrator 8 格式，每页一个 AI。文字转为轮廓，位图会省略，渐变和透明度等效果可能简化。").weak());
                if !state.details.is_empty() {
                    egui::ScrollArea::vertical()
                        .id_salt("cdr-conversion-details")
                        .max_height(148.)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.;
                            for detail in &state.details {
                                ui.add(egui::Label::new(RichText::new(detail).small()).wrap());
                            }
                        });
                }
            }
        });
    intent
}
fn edit<'a>(text: &'a mut String, hint: &'a str) -> TextEdit<'a> {
    TextEdit::singleline(text)
        .hint_text(hint)
        .font(egui::FontId::proportional(13.))
        .margin(egui::vec2(10., 6.))
}
fn button(label: &str, size: f32) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(size).color(Color32::WHITE))
        .fill(Color32::from_rgb(76, 175, 80))
        .stroke(egui::Stroke::NONE)
        .corner_radius(4)
}
fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 8.;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.), egui::Sense::hover());
        super::tools::place_left(
            ui,
            rect,
            egui::Label::new(
                RichText::new(title)
                    .size(15.)
                    .family(egui::FontFamily::Name("md-bold".into()))
                    .color(Color32::from_gray(51)),
            ),
        );
        body(ui);
    });
}

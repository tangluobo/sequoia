//! Java settings sub-tabs, including the SSH terminal page selected from a tab.
use super::*;
use egui::Sense;

const GRAYSCALE_TEXT: &str = "uiGrayscaleText";
pub(super) fn grayscale_text(settings: &SettingsState) -> bool {
    settings
        .extra
        .get(GRAYSCALE_TEXT)
        .and_then(|value| value.as_bool())
        // The original Windows launcher uses LCD text, including the connection tree.
        .unwrap_or(!cfg!(windows))
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    System,
    Ssh,
    Rdp,
    Models,
}
#[cfg(test)]
mod tests;
#[derive(Clone)]
pub(super) struct Form {
    sidebar_visible: bool,
    grayscale_text: bool,
    scrollback_lines: usize,
    ssh_terminal_font_name: String,
    ssh_font_filter: String,
    ssh_terminal_font_size: f32,
    ssh_appearance: tomato_core::ssh_terminal::Appearance,
    ssh_service_management_enabled: bool,
    ssh_default_file_view_mode: String,
    rdp_open_mode: String,
}
impl From<&SettingsState> for Form {
    fn from(settings: &SettingsState) -> Self {
        Self {
            sidebar_visible: settings.sidebar_visible,
            grayscale_text: grayscale_text(settings),
            scrollback_lines: settings.scrollback_lines,
            ssh_terminal_font_name: settings.ssh_terminal_font_name.clone(),
            ssh_font_filter: String::new(),
            ssh_terminal_font_size: settings.ssh_terminal_font_size,
            ssh_appearance: settings.ssh_appearance(),
            ssh_service_management_enabled: settings.ssh_service_management_enabled,
            ssh_default_file_view_mode: settings.ssh_default_file_view_mode.clone(),
            rdp_open_mode: super::rdp_windows::global_mode(settings).into(),
        }
    }
}
impl Form {
    fn apply(&self, next: &mut SettingsState, page: Page) {
        match page {
            Page::System => {
                next.sidebar_visible = self.sidebar_visible;
                if self.grayscale_text != grayscale_text(next) {
                    next.extra
                        .insert(GRAYSCALE_TEXT.into(), self.grayscale_text.into());
                }
            }
            Page::Rdp => {
                next.extra
                    .insert("rdpOpenMode".into(), self.rdp_open_mode.clone().into());
            }
            Page::Ssh => {
                next.scrollback_lines = self.scrollback_lines;
                next.ssh_terminal_font_name = if self.ssh_terminal_font_name.trim().is_empty() {
                    "monospace".into()
                } else {
                    self.ssh_terminal_font_name.clone()
                };
                next.ssh_terminal_font_size = self.ssh_terminal_font_size;
                if self.ssh_appearance != next.ssh_appearance() {
                    next.set_ssh_appearance(&self.ssh_appearance);
                }
                next.ssh_service_management_enabled = self.ssh_service_management_enabled;
                next.ssh_default_file_view_mode = self.ssh_default_file_view_mode.clone();
            }
            Page::Models => {}
        }
    }
}
impl TomatoApp {
    pub(super) fn settings_view(&mut self, ui: &mut Ui) {
        page_tabs(ui, &mut self.settings_page);
        if self.settings_page == Page::Models {
            self.model_settings_view(ui);
            return;
        }
        let mut form = self
            .settings_form
            .take()
            .unwrap_or_else(|| Box::new(Form::from(&self.settings)));
        let page = self.settings_page;
        let mut sidebar_changed = false;
        let save = egui::Frame::NONE
            .inner_margin(20)
            .show(ui, |ui| match page {
                Page::Ssh => Self::ssh_settings(ui, &mut form),
                Page::System => {
                    ui.label(RichText::new("系统设置").size(20.).strong());
                    ui.add_space(20.);
                    sidebar_changed = ui
                        .checkbox(&mut form.sidebar_visible, "开启侧边栏")
                        .changed();
                    if crate::font_assets::lcd_enabled(ui.ctx()) {
                        ui.checkbox(&mut form.grayscale_text, "灰阶文字抗锯齿")
                            .on_hover_text(
                                "使用 Windows 原生灰阶字形，消除文字边缘的彩色晕边；保存后立即生效",
                            );
                    }
                    ui.add_space(15.);
                    ui.add(crate::theme::green_button("保存设置")).clicked()
                }
                Page::Rdp => {
                    ui.label(RichText::new("远程桌面").size(20.).strong());
                    ui.add_space(20.);
                    ui.horizontal(|ui| {
                        ui.label("打开方式");
                        mode_combo(
                            ui,
                            "rdp-open-mode-global",
                            &mut form.rdp_open_mode,
                            &[("WINDOW", "独立窗口"), ("TAB", "连接标签页")],
                        );
                    });
                    ui.add(crate::theme::green_button("应用并保存")).clicked()
                }
                Page::Models => unreachable!("model settings use their own editor"),
            })
            .inner;
        if sidebar_changed && !self.save_sidebar_visibility(form.sidebar_visible) {
            form.sidebar_visible = self.settings.sidebar_visible;
        }
        if save && self.save_settings(&form, page) && page == Page::Ssh {
            form.ssh_terminal_font_name = self.settings.ssh_terminal_font_name.clone();
        }
        self.settings_form = Some(form);
    }
    fn ssh_settings(ui: &mut Ui, form: &mut Form) -> bool {
        ui.label(RichText::new("SSH终端").size(20.).strong());
        ui.add_space(15.);
        ui.horizontal_top(|ui|{
            egui::Grid::new("ssh-settings").spacing([10.,12.]).show(ui,|ui|{
                ui.label("字体名称");
                terminal_font_picker(ui, &mut form.ssh_terminal_font_name, &mut form.ssh_font_filter);
                ui.end_row();
                ui.label("字体大小");ui.add(egui::DragValue::new(&mut form.ssh_terminal_font_size).range(6.0..=48.));ui.end_row();
                ui.label("回滚行数");ui.add(egui::DragValue::new(&mut form.scrollback_lines).range(0..=i32::MAX as usize));ui.end_row();
                ui.label("");ui.checkbox(&mut form.ssh_service_management_enabled,"开启服务管理");ui.end_row();
                ui.label("默认文件视图");mode_combo(ui,"ssh-file-view",&mut form.ssh_default_file_view_mode,&[("ICON","图标视图"),("LIST","详细列表"),("COLUMN","多列列表")]);ui.end_row();
            });
            ui.add_space(30.);
            ui.vertical(|ui|{
                ui.label("预览：");
                ui.label(RichText::new("abcdefghijklmnopqrstuvwxyz 0123456789\nABCDEFGHIJKLMNOPQRSTUVWXYZ ~!@#$%^&*()")
                    .font(crate::font_assets::terminal::preview(ui.ctx(),&form.ssh_terminal_font_name,form.ssh_terminal_font_size)));
            });
        });
        ui.add_space(8.);
        egui::CollapsingHeader::new("终端配色与光标").show(ui, |ui| {
            terminal_config::options::appearance(ui, &mut form.ssh_appearance);
        });
        ui.add_space(15.);
        ui.add(crate::theme::green_button("应用并保存")).clicked()
    }
    pub(super) fn save_settings(&mut self, form: &Form, page: Page) -> bool {
        let mut next = self.settings.clone();
        form.apply(&mut next, page);
        self.persist_settings(next, page)
    }
    fn save_sidebar_visibility(&mut self, visible: bool) -> bool {
        let mut next = self.settings.clone();
        next.sidebar_visible = visible;
        let saved = self.persist_settings(next, Page::System);
        if saved {
            self.context.request_repaint();
        }
        saved
    }
    fn persist_settings(&mut self, next: SettingsState, page: Page) -> bool {
        match self.preferences.save(&next) {
            Ok(()) => {
                if grayscale_text(&self.settings) != grayscale_text(&next) {
                    crate::font_assets::set_grayscale(&self.context, grayscale_text(&next));
                }
                self.settings = next;
                self.collaboration_personal_changed();
                self.status = "全局设置已保存（原版 global.json）".into();
                if page == Page::Ssh {
                    if !self.settings.ssh_service_management_enabled {
                        self.ssh_hosts.clear();
                    }
                    crate::font_assets::terminal::ensure(
                        &self.context,
                        &self.settings.ssh_terminal_font_name,
                    );
                    for tab in &mut self.tabs {
                        terminal_config::apply_runtime(tab, &self.settings);
                    }
                }
                true
            }
            Err(error) => {
                self.error = Some(format!("保存全局设置失败：{error:#}"));
                false
            }
        }
    }
}

fn page_tabs(ui: &mut Ui, selected: &mut Page) {
    egui::Panel::left("settings-pages")
        .exact_size(108.)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.fill(crate::theme::NAV_BACKGROUND))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            let font = crate::theme::java_font(12.);
            let font = if ui
                .ctx()
                .fonts(|fonts| fonts.definitions().families.contains_key(&font.family))
            {
                font
            } else {
                egui::FontId::proportional(12.)
            };
            let width = ui.available_width();
            let height = crate::native_tabs::Style::Compact.height();
            let hover = crate::item_hover::ItemHover::new(ui, false);
            for (page, label) in [
                (Page::System, "系统设置"),
                (Page::Ssh, "SSH终端"),
                (Page::Rdp, "远程桌面"),
                (Page::Models, "大模型配置"),
            ] {
                let (row, response) =
                    ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
                if response.clicked() {
                    response.request_focus();
                    *selected = page;
                }
                let active = *selected == page;
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        ui.is_enabled(),
                        active,
                        label,
                    )
                });
                let fill = if active {
                    Color32::from_rgb(252, 255, 255)
                } else if hover.is_over(&response) {
                    Color32::from_gray(216)
                } else {
                    Color32::from_gray(224)
                };
                ui.painter().rect_filled(row, 0, fill);
                ui.painter().hline(
                    row.x_range(),
                    row.bottom() - 0.5,
                    egui::Stroke::new(1., Color32::from_gray(192)),
                );
                if active {
                    ui.painter().vline(
                        row.right() - 0.5,
                        row.y_range(),
                        egui::Stroke::new(1., Color32::BLACK),
                    );
                }
                ui.painter().text(
                    row.left_center() + egui::vec2(12., 0.),
                    egui::Align2::LEFT_CENTER,
                    label,
                    font.clone(),
                    if active {
                        Color32::BLACK
                    } else {
                        Color32::from_gray(85)
                    },
                );
            }
        });
}

fn terminal_font_picker(ui: &mut Ui, selected: &mut String, filter: &mut String) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        let editor = ui.add(TextEdit::singleline(selected).desired_width(190.));
        let arrow = ui
            .scope(|ui| {
                ui.spacing_mut().button_padding.y = 0.;
                ui.spacing_mut().interact_size.y = editor.rect.height();
                ui.add_sized([24., editor.rect.height()], egui::Button::new("▾"))
            })
            .inner;
        if arrow.clicked() {
            filter.clear();
        }
        let anchor = editor.rect.union(arrow.rect);
        egui::Popup::menu(&arrow)
            .anchor(anchor)
            .width(anchor.width())
            .align(egui::RectAlign::BOTTOM_START)
            .align_alternatives(&[])
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(ui.available_width());
                let search = ui.add(
                    TextEdit::singleline(filter)
                        .hint_text("搜索字体")
                        .desired_width(ui.available_width()),
                );
                let Some(names) = crate::font_assets::terminal::names(ui.ctx()) else {
                    ui.label("正在读取系统字体…");
                    return;
                };
                let needle = filter.trim().to_lowercase();
                let matches: Vec<_> = names
                    .iter()
                    .filter(|name| needle.is_empty() || name.to_lowercase().contains(&needle))
                    .collect();
                if matches.is_empty() {
                    ui.label("没有匹配的字体");
                    return;
                }
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                ui.spacing_mut().item_spacing.y = 0.;
                let row_height = 22.;
                ui.spacing_mut().interact_size.y = row_height;
                let mut list = egui::ScrollArea::vertical().max_height(ui.spacing().combo_height);
                if search.changed() {
                    list = list.vertical_scroll_offset(0.);
                }
                list.show_rows(ui, row_height, matches.len(), |ui, rows| {
                    for name in &matches[rows] {
                        if ui
                            .selectable_label(selected.as_str() == name.as_str(), name.as_str())
                            .on_hover_text(name.as_str())
                            .clicked()
                        {
                            selected.clone_from(name);
                            ui.close();
                        }
                    }
                });
            });
    });
}

fn mode_combo(ui: &mut Ui, id: &str, value: &mut String, choices: &[(&str, &str)]) {
    let label = choices
        .iter()
        .find(|(key, _)| *key == value)
        .map(|(_, label)| *label)
        .unwrap_or(choices[0].1);
    egui::ComboBox::from_id_salt(id)
        .width(150.)
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (key, label) in choices {
                ui.selectable_value(value, (*key).into(), *label);
            }
        });
}

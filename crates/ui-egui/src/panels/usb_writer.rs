use super::{Command, Intent};
use egui::{Align, Button, Color32, Frame, Layout, RichText, Stroke, TextEdit, Ui, vec2};
use tomato_core::{Connection, catalog::USB_WRITER};
use tomato_services::{
    backup::Control,
    tools::usb_writer::{Disk, IMAGE_EXTENSIONS, Mode, Request},
};

const IMAGE: &str = "usbWriterImage";
const MODE: &str = "usbWriterMode";
const CONTROL_HEIGHT: f32 = 30.0;
const PICKER_BUTTON_WIDTH: f32 = 94.0;
const WINDOWS_UEFI: &str = "Windows UEFI";
const RAW_IMAGE: &str = "原始镜像（DD）";
const ACCENT: Color32 = Color32::from_rgb(24, 103, 192);

#[derive(Default)]
pub(crate) struct State {
    pub(crate) config: Config,
    devices: Devices,
    selected: Option<usize>,
    confirm: Option<Request>,
    control: Option<Control>,
}

#[derive(Default)]
enum Devices {
    #[default]
    Unscanned,
    Scanning,
    Ready(Vec<Disk>),
}

impl State {
    pub(crate) fn load(connection: &Connection) -> Self {
        let mut state = Self::default();
        state.config = Config::load(connection);
        state
    }

    pub(crate) fn accept(&mut self, disks: Vec<Disk>) {
        self.devices = Devices::Ready(disks);
        self.selected = None;
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(control) = &self.control {
            control.cancel();
        }
    }
}

#[derive(Default)]
pub(crate) struct Config {
    pub(crate) image: String,
    mode: Mode,
}

impl Config {
    fn load(connection: &Connection) -> Self {
        Self {
            image: connection.text(IMAGE).into(),
            mode: if connection.text(MODE) == "raw" {
                Mode::Raw
            } else {
                Mode::WindowsUefi
            },
        }
    }

    fn save(&self, connection: &mut Connection) {
        connection.set(IMAGE, self.image.trim());
        connection.set(
            MODE,
            if self.mode == Mode::Raw {
                "raw"
            } else {
                "windows_uefi"
            },
        );
    }
}

fn disk_label(disk: &Disk) -> String {
    let letters = if disk.letters.is_empty() {
        String::new()
    } else {
        format!(" · {}", disk.letters.join(", "))
    };
    format!(
        "磁盘 {} · {} · {:.1} GiB{letters}",
        disk.number,
        disk.name,
        disk.size as f64 / (1_u64 << 30) as f64
    )
}

pub(super) fn render(
    ui: &mut Ui,
    state: &mut State,
    busy: bool,
    icons: &mut crate::icons::Icons,
) -> Option<Intent> {
    if !cfg!(windows) {
        ui.heading(USB_WRITER.1);
        ui.label("启动盘制作目前支持 Windows。");
        return None;
    }
    egui::ScrollArea::vertical()
        .id_salt("usb-writer-scroll")
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(egui::Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    let width = ui.available_width().min(800.0);
                    ui.vertical_centered(|ui| {
                        ui.allocate_ui_with_layout(
                            vec2(width, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(width);
                                ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
                                header(ui, icons);
                                ui.add_space(6.0);
                                workflow(ui, state, busy)
                            },
                        )
                        .inner
                    })
                    .inner
                })
                .inner
        })
        .inner
}

fn header(ui: &mut Ui, icons: &mut crate::icons::Icons) {
    ui.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(vec2(36.0, 36.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(icon, 8, ACCENT.gamma_multiply(0.10));
        icons.paint(ui, &crate::icons::tool(USB_WRITER.0), icon.shrink(7.0));
        ui.label(RichText::new(USB_WRITER.1).size(21.0).strong());
    });
}

fn workflow(ui: &mut Ui, state: &mut State, busy: bool) -> Option<Intent> {
    if !busy {
        state.control = None;
    }
    let mut scan = !busy && matches!(state.devices, Devices::Unscanned);
    let (disks, placeholder) = match &state.devices {
        Devices::Unscanned => (&[][..], "正在检测 U 盘…"),
        Devices::Scanning if busy => (&[][..], "正在检测 U 盘…"),
        Devices::Scanning => (&[][..], "U 盘检测失败，请刷新"),
        Devices::Ready(disks) if disks.is_empty() => (&[][..], "未检测到可用 U 盘"),
        Devices::Ready(disks) => (disks.as_slice(), "请选择 U 盘"),
    };
    let configuring = !busy && state.confirm.is_none();
    ui.add_enabled_ui(configuring, |ui| {
        surface(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("系统镜像").strong());
            ui.horizontal(|ui| {
                let width = picker_width(ui);
                ui.add_sized(
                    [width, CONTROL_HEIGHT],
                    image_input(&mut state.config.image).desired_width(f32::INFINITY),
                );
                if ui
                    .add_sized([PICKER_BUTTON_WIDTH, CONTROL_HEIGHT], Button::new("浏览…"))
                    .clicked()
                {
                    browse_image(&mut state.config.image);
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new("目标 U 盘").strong());
            scan |= disk_picker(ui, disks, &mut state.selected, placeholder);
            ui.weak("写保护的设备不会出现在列表中。");
        });
        surface(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("刻录模式").strong());
            let windows = (
                Mode::WindowsUefi,
                WINDOWS_UEFI,
                "Windows 安装 ISO。格式化为 FAT32 后复制安装文件。",
            );
            let raw = (
                Mode::Raw,
                RAW_IMAGE,
                "Linux 混合 ISO 或整盘镜像。逐字节写入并读回校验。",
            );
            if ui.available_width() >= 480.0 {
                ui.columns(2, |columns| {
                    mode_choice(&mut columns[0], &mut state.config.mode, windows);
                    mode_choice(&mut columns[1], &mut state.config.mode, raw);
                });
            } else {
                mode_choice(ui, &mut state.config.mode, windows);
                mode_choice(ui, &mut state.config.mode, raw);
            }
        });
    });
    if scan {
        state.devices = Devices::Scanning;
        state.selected = None;
        return Some(Intent::command(Command::ListUsbDisks));
    }
    if let Some(control) = &state.control {
        progress(ui, control);
        return None;
    }
    if state.confirm.is_some() {
        return confirmation(ui, state);
    }
    let target = state.selected.and_then(|index| disks.get(index));
    let start = ui
        .allocate_ui_with_layout(
            vec2(ui.available_width(), CONTROL_HEIGHT),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.add_enabled(
                    !busy && target.is_some() && !state.config.image.trim().is_empty(),
                    action_button("开始刻录", ACCENT),
                )
            },
        )
        .inner;
    if start.clicked()
        && let Some(disk) = target
    {
        state.confirm = Some(Request {
            disk: disk.clone(),
            image: state.config.image.trim().into(),
            mode: state.config.mode,
            verify: true,
        });
        let intent = confirmation(ui, state);
        ui.scroll_to_cursor(Some(Align::Max));
        return intent;
    }
    None
}

fn surface(ui: &Ui) -> Frame {
    Frame::new()
        .fill(ui.visuals().window_fill)
        .stroke(ui.visuals().window_stroke)
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(16, 12))
}

fn picker_width(ui: &Ui) -> f32 {
    (ui.available_width() - PICKER_BUTTON_WIDTH - ui.spacing().item_spacing.x).max(0.0)
}

fn disk_picker(
    ui: &mut Ui,
    disks: &[Disk],
    selected: &mut Option<usize>,
    placeholder: &str,
) -> bool {
    ui.horizontal(|ui| {
        let width = picker_width(ui);
        ui.allocate_ui_with_layout(
            vec2(width, CONTROL_HEIGHT),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_width(width);
                ui.spacing_mut().button_padding.y = 6.0;
                let label = selected.and_then(|index| disks.get(index)).map(disk_label);
                let response = ui
                    .add_enabled_ui(!disks.is_empty(), |ui| {
                        egui::ComboBox::from_id_salt("usb-writer-target")
                            .width(width)
                            .truncate()
                            .selected_text(label.as_deref().unwrap_or(placeholder))
                            .show_ui(ui, |ui| {
                                for (index, disk) in disks.iter().enumerate() {
                                    ui.selectable_value(selected, Some(index), disk_label(disk));
                                }
                            })
                    })
                    .inner
                    .response;
                if let Some(label) = label {
                    response.on_hover_text(label);
                }
            },
        );
        ui.add_sized(
            [PICKER_BUTTON_WIDTH, CONTROL_HEIGHT],
            Button::new("刷新 U 盘"),
        )
        .clicked()
    })
    .inner
}

fn mode_choice(ui: &mut Ui, selected: &mut Mode, (mode, title, help): (Mode, &str, &str)) {
    let visuals = ui.visuals();
    let (fill, stroke) = if *selected == mode {
        (
            ACCENT.gamma_multiply(0.08),
            Stroke::new(1.0, ACCENT.gamma_multiply(0.72)),
        )
    } else {
        (visuals.faint_bg_color, visuals.window_stroke)
    };
    Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_size(vec2(ui.available_width(), 70.0));
            ui.radio_value(selected, mode, RichText::new(title).strong());
            if ui
                .add(egui::Label::new(RichText::new(help).weak()).sense(egui::Sense::click()))
                .clicked()
            {
                *selected = mode;
            }
        });
}

fn action_button(label: &str, color: Color32) -> Button<'_> {
    Button::new(RichText::new(label).color(Color32::WHITE))
        .fill(color)
        .stroke(Stroke::NONE)
        .corner_radius(5)
        .min_size(vec2(106.0, CONTROL_HEIGHT))
}

fn progress(ui: &mut Ui, control: &Control) {
    surface(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new("刻录进度").strong());
        if let Some((done, total, stage)) =
            control.read(|p| (p.records, p.total, p.logs.back().cloned()))
        {
            ui.label(stage.as_deref().unwrap_or("正在准备刻录…"));
            if total > 0 {
                ui.add(
                    egui::ProgressBar::new((done as f64 / total as f64) as f32).show_percentage(),
                );
            }
        }
        if ui
            .add_enabled(!control.cancelled(), Button::new("取消刻录"))
            .clicked()
        {
            control.cancel();
        }
    });
}

fn confirmation(ui: &mut Ui, state: &mut State) -> Option<Intent> {
    let request = state.confirm.as_ref()?;
    let warning = ui.visuals().error_fg_color;
    let (cancel, apply) = surface(ui)
        .stroke(Stroke::new(1.0, warning.gamma_multiply(0.60)))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("确认清空并刻录 U 盘").strong().color(warning));
            ui.label("目标设备上的所有数据将被清除。请核对设备和容量。");
            ui.label(RichText::new(disk_label(&request.disk)).strong());
            ui.label(request.image.display().to_string());
            ui.weak(match request.mode {
                Mode::WindowsUefi => WINDOWS_UEFI,
                Mode::Raw => RAW_IMAGE,
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let apply = ui
                    .add(action_button("清空并开始", Color32::from_rgb(176, 42, 50)))
                    .clicked();
                let cancel = ui
                    .add(Button::new("取消").min_size(vec2(66.0, CONTROL_HEIGHT)))
                    .clicked();
                (cancel, apply)
            })
            .inner
        })
        .inner;
    if apply {
        let context = ui.ctx().clone();
        let control = Control::new(move || context.request_repaint());
        state.control = Some(control.clone());
        return Some(Intent::command(Command::WriteUsbDisk {
            request: state.confirm.take()?,
            control: Some(control),
        }));
    }
    if cancel || ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        state.confirm = None;
    }
    None
}

pub(crate) fn connection_fields(ui: &mut Ui, connection: &mut Connection) {
    let mut config = Config::load(connection);
    ui.label("系统镜像");
    ui.horizontal(|ui| {
        ui.add(image_input(&mut config.image).desired_width(300.0));
        if ui.button("浏览…").clicked() {
            browse_image(&mut config.image);
        }
    });
    ui.end_row();
    ui.label("刻录模式");
    ui.horizontal(|ui| {
        ui.radio_value(&mut config.mode, Mode::WindowsUefi, WINDOWS_UEFI);
        ui.radio_value(&mut config.mode, Mode::Raw, RAW_IMAGE);
    });
    ui.end_row();
    config.save(connection);
}

fn image_input(image: &mut String) -> TextEdit<'_> {
    TextEdit::singleline(image).hint_text("选择 ISO 或磁盘镜像")
}

fn browse_image(image: &mut String) {
    if let Some(file) = rfd::FileDialog::new()
        .set_title("选择系统镜像")
        .add_filter("系统镜像", IMAGE_EXTENSIONS)
        .pick_file()
    {
        *image = file.to_string_lossy().into_owned();
    }
}

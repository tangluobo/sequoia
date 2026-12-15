use egui::{Color32, Ui};
use tomato_core::ssh_terminal::{
    AntiIdle, Appearance, Backspace, CLASSIC, CursorShape, KeyMapping, MAPPABLE_KEYS, Options,
    TerminalType,
};
mod import_keymap;
pub(crate) use import_keymap::KeymapImport;

pub(crate) fn logon(ui: &mut Ui, config: &mut tomato_core::ssh_terminal::logon::Logon) {
    use tomato_core::ssh_terminal::logon::{MAX_STEPS, Phase, Step};
    ui.checkbox(&mut config.enabled, "启用自动登录");
    ui.horizontal(|ui| {
        ui.label("执行阶段");
        ui.selectable_value(&mut config.phase, Phase::Shell, "Shell 提示");
        ui.selectable_value(&mut config.phase, Phase::Authentication, "SSH 键盘交互认证");
    });
    let shell = config.phase == Phase::Shell;
    if shell {
        ui.horizontal(|ui| {
            ui.label("每步等待时间");
            ui.add(
                egui::DragValue::new(&mut config.timeout_seconds)
                    .range(1..=300)
                    .suffix(" 秒"),
            );
        });
    }
    ui.label("按从上到下的顺序匹配提示并发送内容。");
    let count = config.steps.len();
    let mut remove = None;
    let mut swap = None;
    for (index, step) in config.steps.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("等待");
                ui.add(
                    egui::TextEdit::singleline(&mut step.expect)
                        .desired_width(120.)
                        .char_limit(512),
                );
                ui.label("发送");
                ui.add(
                    egui::TextEdit::singleline(&mut step.send)
                        .password(step.hidden)
                        .desired_width(120.)
                        .char_limit(4096),
                );
                if ui
                    .add_enabled(index > 0, egui::Button::new("上移"))
                    .clicked()
                {
                    swap = Some((index, index - 1));
                }
                if ui
                    .add_enabled(index + 1 < count, egui::Button::new("下移"))
                    .clicked()
                {
                    swap = Some((index, index + 1));
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut step.hidden, "隐藏发送内容");
                if shell {
                    ui.checkbox(&mut step.append_return, "追加回车");
                }
                if ui.button("删除").clicked() {
                    remove = Some(index);
                }
            });
        });
        ui.separator();
    }
    if let Some(index) = remove {
        config.steps.remove(index);
    } else if let Some((first, second)) = swap {
        config.steps.swap(first, second);
    }
    if ui
        .add_enabled(count < MAX_STEPS, egui::Button::new("添加步骤"))
        .clicked()
    {
        config.steps.push(Step::default());
    }
    ui.label(if shell {
        "重新连接后生效。终端右键菜单可停止本次自动登录。"
    } else {
        "重新连接后生效。遇到未配置的认证提示时继续手动输入。"
    });
}

pub(crate) fn appearance(ui: &mut Ui, value: &mut Appearance) {
    ui.horizontal_wrapped(|ui| {
        ui.label("预设配色");
        for (label, fg, bg, selection) in [
            (
                "经典",
                CLASSIC.foreground,
                CLASSIC.background,
                CLASSIC.selection,
            ),
            ("浅色", [35, 44, 56], [250, 251, 253], [205, 232, 255]),
            ("深蓝", [211, 231, 246], [18, 30, 49], [57, 84, 121]),
            ("墨绿", [185, 235, 204], [16, 30, 25], [44, 82, 67]),
        ] {
            if ui.button(label).clicked() {
                value.palette = CLASSIC;
                value.palette.foreground = fg;
                value.palette.background = bg;
                value.palette.selection = selection;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        swatch(ui, "前景", &mut value.palette.foreground);
        swatch(ui, "背景", &mut value.palette.background);
        swatch(ui, "选区", &mut value.palette.selection);
    });
    ui.checkbox(&mut value.ansi_colors, "显示远程 ANSI 和真彩颜色");
    egui::CollapsingHeader::new("ANSI 16 色").show(ui, |ui| {
        for (row, colors) in value.palette.ansi.chunks_mut(8).enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(if row == 0 { "普通" } else { "高亮" });
                for (index, color) in colors.iter_mut().enumerate() {
                    ui.color_edit_button_srgb(color)
                        .on_hover_text(format!("ANSI {}", row * 8 + index));
                }
            });
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("光标");
        let options = [
            (CursorShape::Block, "方块"),
            (CursorShape::Underline, "下划线"),
            (CursorShape::Bar, "竖线"),
        ];
        let current = options
            .iter()
            .find(|(shape, _)| *shape == value.cursor_shape)
            .unwrap()
            .1;
        egui::ComboBox::from_id_salt("terminal-cursor-shape")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (shape, label) in options {
                    ui.selectable_value(&mut value.cursor_shape, shape, label);
                }
            });
        ui.checkbox(&mut value.cursor_blink, "闪烁");
        let mut custom = value.cursor_color.is_some();
        if ui.checkbox(&mut custom, "自定义光标颜色").changed() {
            value.cursor_color = custom.then_some(value.palette.foreground);
        }
        if let Some(color) = &mut value.cursor_color {
            ui.color_edit_button_srgb(color);
        }
    });
    let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    egui::Frame::NONE
        .fill(rgb(value.palette.background))
        .inner_margin(8)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new("user@host ~$ ")
                        .monospace()
                        .color(rgb(value.palette.foreground)),
                );
                for color in value.palette.ansi.iter().take(8).skip(1) {
                    let color = if value.ansi_colors {
                        *color
                    } else {
                        value.palette.foreground
                    };
                    ui.label(egui::RichText::new("Aa").monospace().color(rgb(color)));
                }
            });
        });
}

fn swatch(ui: &mut Ui, label: &str, color: &mut [u8; 3]) {
    ui.label(label);
    ui.color_edit_button_srgb(color);
}

pub(crate) fn emulation(ui: &mut Ui, options: &mut Options) {
    ui.horizontal(|ui| {
        ui.label("终端类型（TERM）");
        egui::ComboBox::from_id_salt("ssh-terminal-type")
            .selected_text(options.terminal_type.name())
            .show_ui(ui, |ui| {
                for value in TerminalType::ALL {
                    ui.selectable_value(&mut options.terminal_type, value, value.name());
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label("Backspace 发送");
        ui.selectable_value(&mut options.backspace, Backspace::ControlH, "Ctrl+H");
        ui.selectable_value(&mut options.backspace, Backspace::Delete, "DEL");
    });
    ui.label("终端类型和远端退格设置在重新连接后生效。");
}

pub(crate) fn anti_idle(ui: &mut Ui, value: &mut AntiIdle) {
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(matches!(value, AntiIdle::Off), "关闭")
            .clicked()
        {
            *value = AntiIdle::Off;
        }
        if ui
            .selectable_label(matches!(value, AntiIdle::Protocol { .. }), "SSH 协议心跳")
            .clicked()
            && !matches!(value, AntiIdle::Protocol { .. })
        {
            *value = AntiIdle::default();
        }
        if ui
            .selectable_label(matches!(value, AntiIdle::Text { .. }), "定时发送字符")
            .clicked()
            && !matches!(value, AntiIdle::Text { .. })
        {
            *value = AntiIdle::Text {
                seconds: 60,
                idle_only: true,
                sequence: String::new(),
            };
        }
    });
    match value {
        AntiIdle::Off => {}
        AntiIdle::Protocol {
            seconds,
            max_missed,
        } => {
            interval(ui, seconds);
            ui.horizontal(|ui| {
                ui.label("未应答次数上限");
                ui.add(egui::DragValue::new(max_missed).range(1..=20));
            });
        }
        AntiIdle::Text {
            seconds,
            idle_only,
            sequence,
        } => {
            interval(ui, seconds);
            ui.checkbox(idle_only, "仅在终端空闲时发送");
            ui.horizontal(|ui| {
                ui.label("发送内容");
                ui.add(egui::TextEdit::singleline(sequence).desired_width(220.));
            });
            ui.label("支持 \\r、\\n、\\t、\\e 和 \\xNN。内容将发送到远端 Shell。");
        }
    }
    ui.label("重新连接后生效。");
}

fn interval(ui: &mut Ui, seconds: &mut u32) {
    ui.horizontal(|ui| {
        ui.label("发送间隔");
        ui.add(egui::DragValue::new(seconds).range(1..=3600).suffix(" 秒"));
    });
}

pub(crate) fn keyboard(ui: &mut Ui, options: &mut Options) {
    use tomato_core::ssh_terminal::keymap::Kind;
    ui.checkbox(&mut options.confirm_multiline_paste, "粘贴多行前确认");
    ui.checkbox(
        &mut options.allow_local_key_actions,
        "允许运行键位映射中的脚本和本地程序",
    );
    ui.label("自定义按键动作");
    let mut remove = None;
    for (index, mapping) in options.key_mappings.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("mapped-key")
                    .width(92.)
                    .selected_text(&mapping.key)
                    .show_ui(ui, |ui| {
                        for &key in MAPPABLE_KEYS {
                            ui.selectable_value(&mut mapping.key, key.into(), key);
                        }
                    });
                ui.checkbox(&mut mapping.ctrl, "Ctrl");
                ui.checkbox(&mut mapping.alt, "Alt");
                ui.checkbox(&mut mapping.shift, "Shift");
                let selected = match mapping.kind {
                    Kind::Send => "发送字符",
                    Kind::Script => "运行脚本",
                    Kind::Program => "启动程序",
                };
                egui::ComboBox::from_id_salt("mapped-action")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut mapping.kind, Kind::Send, "发送字符");
                        ui.selectable_value(&mut mapping.kind, Kind::Script, "运行脚本");
                        ui.selectable_value(&mut mapping.kind, Kind::Program, "启动程序");
                    });
                ui.add(
                    egui::TextEdit::singleline(&mut mapping.sequence)
                        .desired_width(140.)
                        .hint_text(if mapping.kind == Kind::Send {
                            "发送内容"
                        } else {
                            "文件路径及参数"
                        }),
                );
                if ui.button("删除").clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        options.key_mappings.remove(index);
    }
    if ui
        .add_enabled(
            options.key_mappings.len() < 32,
            egui::Button::new("添加映射"),
        )
        .clicked()
    {
        let key = MAPPABLE_KEYS
            .iter()
            .copied()
            .find(|&key| {
                !options.key_mappings.iter().any(|mapping| {
                    mapping.key == key && !mapping.ctrl && !mapping.alt && !mapping.shift
                })
            })
            .unwrap_or("F1");
        options.key_mappings.push(KeyMapping {
            key: key.into(),
            ctrl: false,
            alt: false,
            shift: false,
            sequence: String::new(),
            kind: Kind::Send,
        });
    }
}

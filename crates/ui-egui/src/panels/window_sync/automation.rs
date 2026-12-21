use super::*;
use crate::tabs::window_sync::title_of;
use tomato_core::{
    catalog::AUTO_KEYS,
    window_sync::automation::{LEGACY_KEYS, Mode, SLOT_COUNT, Target},
};

pub(super) fn render(ui: &mut Ui, state: &mut State, catalog: &[Connection]) -> Option<Intent> {
    let locked =
        state.desktop.running || state.desktop.automation.starting || state.desktop.searching;
    let mut intent = None;
    ui.add_space(8.);
    ui.add_enabled_ui(!locked, |ui| {
        ui.horizontal(|ui| {
            ui.label("窗口名称");
            let title =
                ui.add(TextEdit::singleline(&mut state.profile.title).hint_text("按窗口标题查找"));
            if title.changed() {
                state.clear_windows();
            }
            if ui.button("查找窗口").clicked()
                || title.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                state.find();
            }
            ui.checkbox(&mut state.profile.background, "允许后台执行");
        });
        ui.horizontal(|ui| {
            ui.label("角色标题规则");
            if ui
                .add(
                    TextEdit::singleline(&mut state.profile.role_title)
                        .hint_text("可选，例如 游戏 - {角色}"),
                )
                .changed()
            {
                state.clear_windows();
            }
        });
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut state.automation_settings_mut().mode,
                Mode::Slots,
                "槽位模式",
            );
            ui.selectable_value(
                &mut state.automation_settings_mut().mode,
                Mode::Roles,
                "角色模式",
            );
        });
    });
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                state.desktop.running || !locked && !state.desktop.windows.is_empty(),
                crate::theme::green_button(if state.desktop.running {
                    "停止自动按键"
                } else {
                    "开始自动按键"
                }),
            )
            .clicked()
        {
            if state.desktop.running {
                state.toggle();
            } else {
                state.start_automation();
                if state.desktop.automation.starting {
                    intent = Some(Intent::RememberWindowAutomation);
                }
            }
        }
        if state.desktop.running {
            ui.label(format!("已投递 {} 次按键", state.desktop.forwarded));
        }
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("auto-keys-config")
        .show(ui, |ui| {
            ui.add_enabled_ui(!locked, |ui| {
                if !state.desktop.windows.is_empty() {
                    window_list(ui, state);
                    ui.separator();
                }
                slot_list(ui, state);
                if state.automation_settings().mode == Mode::Roles {
                    ui.separator();
                    role_list(ui, state);
                }
                ui.separator();
                let profile_intent = profiles(ui, state, catalog);
                if intent.is_none() {
                    intent = profile_intent;
                }
            });
            if !state.desktop.automation.log.is_empty() {
                egui::CollapsingHeader::new("运行记录").show(ui, |ui| {
                    for (message, error) in state.desktop.automation.log.iter().rev() {
                        if *error {
                            ui.colored_label(ui.visuals().error_fg_color, message);
                        } else {
                            ui.label(message);
                        }
                    }
                });
            }
        });
    intent
}

fn window_list(ui: &mut Ui, state: &mut State) {
    ui.label("目标窗口");
    egui::ScrollArea::vertical()
        .id_salt("auto-keys-windows")
        .max_height(145.)
        .show(ui, |ui| {
            egui::Grid::new("auto-keys-windows-grid")
                .striped(true)
                .show(ui, |ui| {
                    for index in 0..state.desktop.windows.len() {
                        let label = automation_window_label(state, index);
                        ui.checkbox(&mut state.desktop.targets[index], label);
                        let mut alias = state
                            .desktop
                            .automation
                            .aliases
                            .get(index)
                            .cloned()
                            .unwrap_or_default();
                        if ui
                            .add(
                                TextEdit::singleline(&mut alias)
                                    .hint_text("角色备注")
                                    .char_limit(64)
                                    .desired_width(125.),
                            )
                            .changed()
                        {
                            state.set_alias(index, alias);
                        }
                        if ui.small_button("查看窗口").clicked() {
                            state.desktop.automation.window_to_show = index;
                            state.show_automation_window();
                        }
                        ui.end_row();
                    }
                });
        });
}

fn automation_window_label(state: &State, index: usize) -> String {
    let label = state
        .role_at(index)
        .map_or_else(|| format!("窗口 {}", index + 1), |role| role.name);
    format!(
        "{label} · PID {}",
        state.desktop.windows[index].process_id()
    )
}

fn slot_list(ui: &mut Ui, state: &mut State) {
    let per_slot = state.automation_settings().mode == Mode::Slots;
    egui::Grid::new("automatic-key-slots")
        .striped(true)
        .show(ui, |ui| {
            ui.label(if per_slot {
                "启用 / 槽位"
            } else {
                "槽位"
            });
            ui.label("按键");
            ui.label("间隔（秒）");
            if per_slot {
                ui.label("目标窗口");
            }
            ui.end_row();
            for index in 0..SLOT_COUNT {
                {
                    let slot = &mut state.automation_settings_mut().slots[index];
                    let label = format!("{}", index + 1);
                    if per_slot {
                        ui.checkbox(&mut slot.enabled, label);
                    } else {
                        ui.label(label);
                    }
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut slot.key)
                                .desired_width(88.)
                                .char_limit(32),
                        );
                        egui::ComboBox::from_id_salt(("common-key", index))
                            .width(20.)
                            .selected_text("")
                            .show_ui(ui, |ui| {
                                for key in LEGACY_KEYS {
                                    if ui.selectable_label(slot.key == key, key).clicked() {
                                        slot.key = key.into();
                                    }
                                }
                            });
                    });
                    ui.add(
                        TextEdit::singleline(&mut slot.seconds)
                            .desired_width(75.)
                            .char_limit(16),
                    );
                    if per_slot {
                        target_picker(ui, state, index);
                    }
                }
                ui.end_row();
            }
        });
}

fn target_picker(ui: &mut Ui, state: &mut State, slot: usize) {
    let selected = state.desktop.automation.specific[slot];
    let target = &state.automation_settings().slots[slot].target;
    let label = selected
        .filter(|&index| index < state.desktop.windows.len())
        .map(|index| automation_window_label(state, index))
        .unwrap_or_else(|| match target {
            Target::Checked => "全部勾选窗口".into(),
            Target::Role(role) => role.name.clone(),
            Target::Window(_) => "指定窗口".into(),
            Target::LegacyIndex(index) => format!("旧窗口 {index}（请重选）"),
        });
    let mut choice = None;
    egui::ComboBox::from_id_salt(("slot-target", slot))
        .selected_text(label)
        .width(205.)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(*target == Target::Checked, "全部勾选窗口")
                .clicked()
            {
                choice = Some(None);
            }
            for index in 0..state.desktop.windows.len() {
                if ui
                    .selectable_label(
                        selected == Some(index),
                        automation_window_label(state, index),
                    )
                    .clicked()
                {
                    choice = Some(Some(index));
                }
            }
        });
    if let Some(choice) = choice {
        let target = choice
            .map(|index| {
                state
                    .role_at(index)
                    .map(Target::Role)
                    .unwrap_or_else(|| Target::Window(title_of(&state.desktop.windows[index])))
            })
            .unwrap_or_default();
        state.desktop.automation.specific[slot] = choice;
        state.automation_settings_mut().slots[slot].target = target;
    }
}

fn role_list(ui: &mut Ui, state: &mut State) {
    ui.label("角色按键");
    let roles = state.roles();
    if roles.is_empty() {
        ui.label("查找识别到的角色，或在窗口列表中填写角色备注。");
        return;
    }
    for role in roles {
        let settings = state.automation_settings_mut();
        let mut slots = settings.slots_for(&role);
        let before = slots;
        ui.push_id((&role.game, &role.name), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(&role.name);
                for (index, checked) in slots.iter_mut().enumerate() {
                    let key = settings.slots[index].key.trim();
                    ui.checkbox(checked, format!("{} {key}", index + 1));
                }
            });
        });
        if slots != before {
            settings.set_role_slots(role, slots);
        }
    }
}

fn profiles(ui: &mut Ui, state: &mut State, catalog: &[Connection]) -> Option<Intent> {
    let current = state
        .connection_id
        .as_ref()
        .and_then(|id| catalog.iter().find(|connection| &connection.id == id));
    let mut intent = None;
    ui.horizontal_wrapped(|ui| {
        if let Some(connection) = current
            && ui.button("保存方案").clicked()
        {
            let mut draft = connection.clone();
            state.profile.save(&mut draft);
            intent = Some(Intent::SaveWindowAutomation(draft));
        }
        if ui
            .button(if current.is_some() {
                "另存方案…"
            } else {
                "保存为方案…"
            })
            .clicked()
        {
            let mut draft = Connection::new("TOOL");
            draft.name.clear();
            draft.set("toolType", AUTO_KEYS.0);
            state.profile.save(&mut draft);
            intent = Some(Intent::EditWindowSyncConnection(draft));
        }
        let selected = &mut state.desktop.automation.selected_profile;
        let label = catalog
            .iter()
            .find(|connection| &connection.id == selected)
            .map_or("已保存方案", |connection| connection.name.as_str());
        egui::ComboBox::from_id_salt("saved-auto-key-profiles")
            .selected_text(label)
            .show_ui(ui, |ui| {
                for connection in catalog.iter().filter(|connection| {
                    connection.kind() == "TOOL" && connection.text("toolType") == AUTO_KEYS.0
                }) {
                    ui.selectable_value(selected, connection.id.clone(), &connection.name);
                }
            });
        if ui
            .add_enabled(!selected.is_empty(), egui::Button::new("打开"))
            .clicked()
        {
            intent = Some(Intent::OpenWindowAutomation(selected.clone()));
        }
        if ui
            .add_enabled(!selected.is_empty(), egui::Button::new("删除方案…"))
            .clicked()
        {
            intent = Some(Intent::DeleteWindowAutomation(selected.clone()));
        }
        if ui.button("导入旧方案…").clicked() {
            state.import_automation();
        }
    });
    intent
}

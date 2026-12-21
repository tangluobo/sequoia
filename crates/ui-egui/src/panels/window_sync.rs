use super::*;
#[cfg(windows)]
mod automation;
use crate::tabs::window_sync::State;
use tomato_core::{
    Connection,
    window_sync::{Kind, Profile},
};

pub(crate) fn connection_fields(ui: &mut Ui, draft: &mut Connection, kind: Kind) {
    let mut profile = Profile::from_connection(draft);
    let mut changed = false;
    ui.label("窗口名称：");
    changed |= ui.text_edit_singleline(&mut profile.title).changed();
    ui.end_row();
    ui.label("角色标题规则：");
    changed |= ui
        .add(
            egui::TextEdit::singleline(&mut profile.role_title)
                .hint_text("可选，例如 游戏 - {角色}"),
        )
        .changed();
    ui.end_row();
    if kind != Kind::Automation {
        ui.label("启停快捷键：");
        changed |= ui
            .add(egui::TextEdit::singleline(&mut profile.hotkey).hint_text("例如 Ctrl+F8，可留空"))
            .changed();
        ui.end_row();
    }
    ui.label("");
    changed |= settings(ui, &mut profile, kind);
    ui.end_row();
    if changed {
        profile.save(draft);
    }
}

fn settings(ui: &mut Ui, profile: &mut Profile, kind: Kind) -> bool {
    match kind {
        Kind::Keyboard => ui
            .checkbox(&mut profile.background, "后台发送按键")
            .changed(),
        Kind::Automation => ui
            .checkbox(&mut profile.background, "允许后台执行")
            .changed(),
        Kind::Mouse => {
            ui.horizontal(|ui| {
                let left = ui.checkbox(&mut profile.left, "左键").changed();
                let right = ui.checkbox(&mut profile.right, "右键").changed();
                left || right
            })
            .inner
        }
    }
}

#[cfg(not(windows))]
pub(super) fn render(ui: &mut Ui, state: &mut State, _catalog: &[Connection]) -> Option<Intent> {
    let _ = state;
    ui.label("窗口输入同步需要 Windows");
    None
}

#[cfg(windows)]
pub(super) fn render(ui: &mut Ui, state: &mut State, catalog: &[Connection]) -> Option<Intent> {
    use tomato_core::catalog::{KEYBOARD_SYNC, MOUSE_SYNC};

    state.activate(ui.ctx());
    if state.kind == Kind::Automation {
        return automation::render(ui, state, catalog);
    }
    let desktop = &mut state.desktop;
    let (mut find, mut configure, mut toggle, mut send, mut save) =
        (false, false, false, false, false);
    let mut title_changed = false;
    ui.add_space(8.);
    ui.add_enabled_ui(!desktop.running && !desktop.searching, |ui| {
        ui.horizontal(|ui| {
            ui.label("窗口名称");
            let title = ui.add(
                egui::TextEdit::singleline(&mut state.profile.title).hint_text("按窗口标题查找"),
            );
            title_changed = title.changed();
            find = ui.button("查找窗口").clicked()
                || title.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !state.saved {
                save = ui.button("新建同步连接…").clicked();
            }
        });
        ui.horizontal(|ui| {
            configure |= settings(ui, &mut state.profile, state.kind);
            ui.label("启停快捷键");
            ui.add(
                egui::TextEdit::singleline(&mut state.profile.hotkey)
                    .desired_width(130.)
                    .hint_text("Ctrl+F8"),
            );
            configure |= ui.button("应用快捷键").clicked();
        });
        ui.horizontal(|ui| {
            ui.label("角色标题规则");
            ui.add(
                egui::TextEdit::singleline(&mut state.profile.role_title)
                    .hint_text("可选，例如 游戏 - {角色}，查找时使用"),
            );
        });
    });
    ui.separator();
    if !title_changed && !desktop.windows.is_empty() {
        ui.add_enabled_ui(!desktop.running, |ui| {
            if state.kind == Kind::Mouse {
                ui.horizontal(|ui| {
                    ui.label("主窗口");
                    configure |=
                        window_select(ui, "sync-source", &desktop.windows, &mut desktop.source);
                });
                ui.label("目标窗口");
            } else {
                ui.label("同步窗口（任一勾选窗口在前台时，按键同步到其余勾选窗口）");
            }
            egui::ScrollArea::vertical()
                .id_salt("window-sync-targets")
                .max_height(250.)
                .show(ui, |ui| {
                    for (index, window) in desktop.windows.iter().enumerate() {
                        if state.kind == Kind::Keyboard || index != desktop.source {
                            configure |= ui
                                .checkbox(&mut desktop.targets[index], window_label(window))
                                .changed();
                        }
                    }
                });
        });
        if state.kind == Kind::Keyboard {
            ui.separator();
            ui.add_enabled_ui(!desktop.running, |ui| {
                ui.horizontal(|ui| {
                    ui.label("发送到");
                    window_select(ui, "sync-send-to", &desktop.windows, &mut desktop.send_to);
                    ui.add(
                        egui::TextEdit::singleline(&mut desktop.key)
                            .desired_width(120.)
                            .hint_text("按键或组合键"),
                    );
                    send = ui
                        .add_enabled(
                            !desktop.key.trim().is_empty(),
                            egui::Button::new("发送按键"),
                        )
                        .clicked();
                });
            });
        }
    }
    let has_targets = if state.kind == Kind::Keyboard {
        desktop
            .targets
            .iter()
            .filter(|enabled| **enabled)
            .take(2)
            .count()
            == 2
    } else {
        desktop
            .targets
            .iter()
            .enumerate()
            .any(|(index, enabled)| index != desktop.source && *enabled)
    };
    toggle |= ui
        .add_enabled(
            desktop.running || has_targets && !desktop.searching,
            crate::theme::green_button(if desktop.running {
                "停止同步"
            } else {
                "开始同步"
            }),
        )
        .clicked();
    if state.kind == Kind::Keyboard && desktop.running {
        let source = desktop
            .keyboard_source
            .as_ref()
            .map_or_else(|| "等待勾选窗口获得焦点".into(), window_label);
        ui.label(format!(
            "{source}   ·   已投递 {} 次按键",
            desktop.forwarded
        ));
    }
    if title_changed {
        state.clear_windows();
        configure = false;
        toggle = false;
    }
    if find {
        state.find();
    } else if configure {
        state.configure();
    }
    if toggle {
        if !state.desktop.running && !configure {
            state.configure();
        }
        state.toggle();
    }
    if send {
        state.send_key();
    }
    if save {
        let mut draft = Connection::new("TOOL");
        draft.name.clear();
        draft.set(
            "toolType",
            match state.kind {
                Kind::Keyboard => KEYBOARD_SYNC.0,
                Kind::Mouse => MOUSE_SYNC.0,
                Kind::Automation => unreachable!(),
            },
        );
        state.profile.save(&mut draft);
        return Some(Intent::EditWindowSyncConnection(draft));
    }
    None
}

#[cfg(windows)]
fn window_select(
    ui: &mut Ui,
    id: &str,
    windows: &[tomato_services::window_sync::Window],
    selected: &mut usize,
) -> bool {
    let before = *selected;
    let label = windows.get(before).map(window_label).unwrap_or_default();
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .width(280.)
        .show_ui(ui, |ui| {
            for (index, window) in windows.iter().enumerate() {
                ui.selectable_value(selected, index, window_label(window));
            }
        });
    *selected != before
}

#[cfg(windows)]
fn window_label(window: &tomato_services::window_sync::Window) -> String {
    let detail = format!("{} · PID {}", window.title, window.process_id());
    if let Some(role) = &window.role {
        format!("{role} · {detail}")
    } else {
        detail
    }
}

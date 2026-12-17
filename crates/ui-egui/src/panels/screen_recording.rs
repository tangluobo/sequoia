use super::{Intent, Ui};
use crate::tabs::screen_recording::{Mode, State};
use std::time::Duration;
use tomato_core::screen_recording::{MAX_BITRATE, MAX_FPS, MIN_BITRATE, Resolution, Settings};
use tomato_services::{
    commands::Command,
    screen_recording::{Phase, Request, Target},
};

pub(super) fn render(
    ui: &mut Ui,
    state: &mut State,
    busy: bool,
    error: Option<&str>,
) -> Option<Intent> {
    state.poll_directories();
    if !busy {
        state.control = None;
    }
    let progress_label = match state.control.as_ref().map(|control| control.phase()) {
        Some(Phase::Preparing) => {
            if state
                .sources
                .as_ref()
                .is_some_and(|sources| sources.system_picker)
            {
                if state
                    .control
                    .as_ref()
                    .is_some_and(|control| control.stopping())
                {
                    "请关闭系统录制来源选择弹窗".into()
                } else {
                    "请在系统弹窗选择窗口或屏幕".into()
                }
            } else {
                "正在获取录制画面…".into()
            }
        }
        Some(Phase::Recording(timer)) => format!(
            "{}  {}",
            if timer.paused() {
                "已暂停"
            } else {
                "录制中"
            },
            clock(timer.elapsed().as_secs())
        ),
        Some(Phase::Finalizing) => "正在保存 MP4…".into(),
        None if busy => "正在读取或保存设置…".into(),
        None => String::new(),
    };
    let error = error.or(state.shortcut_error.as_deref());
    if let Some(message) = error
        .or_else(|| (!progress_label.is_empty()).then_some(progress_label.as_str()))
        .or(state.notice)
        .or_else(|| state.shortcuts_pending().then_some("正在等待系统注册"))
    {
        super::status::bottom(ui, message, error.is_some());
    }
    let mut action = None;
    if !busy && !state.requested_settings {
        state.requested_settings = true;
        action = Some(Request::Load {
            path: state.path.clone(),
        });
    } else if !busy && state.snapshot.is_some() && !state.requested_sources {
        state.requested_sources = true;
        action = Some(Request::Sources);
    }
    let mut start = false;
    egui::Frame::new().inner_margin(12).show(ui, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.set_width(ui.available_width().min(680.));
            card(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong("录制来源");
                        if ui.button("刷新来源").clicked() {
                            action = Some(Request::Sources);
                        }
                    });
                    sources(ui, state);
                });
            });
            card(ui, |ui| {
                ui.strong("保存目录");
                if state.snapshot.is_some() {
                    directory(ui, state, busy);
                } else if ui
                    .add_enabled(!busy, egui::Button::new("重新读取设置"))
                    .clicked()
                {
                    action = Some(Request::Load {
                        path: state.path.clone(),
                    });
                }
            });
            if let Some(snapshot) = &mut state.snapshot {
                card(ui, |ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.strong("视频设置");
                        if settings(ui, &mut snapshot.settings) {
                            state.notice = None;
                        }
                    });
                });
            }
            ui.horizontal_wrapped(|ui| {
                if state.control.is_some() || busy {
                    progress(ui, state);
                } else {
                    let valid = state
                        .snapshot
                        .as_ref()
                        .filter(|snapshot| snapshot.settings.validate().is_ok());
                    start = ui
                        .add_enabled(
                            valid.is_some() && state.target().is_some(),
                            crate::theme::green_button("开始录制"),
                        )
                        .clicked();
                    if ui
                        .add_enabled(valid.is_some(), egui::Button::new("保存设置"))
                        .clicked()
                        && let Some(snapshot) = valid
                    {
                        action = Some(Request::Save {
                            path: state.path.clone(),
                            settings: snapshot.settings.clone(),
                            revision: snapshot.revision.clone(),
                        });
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                let mut enabled = state.has_shortcuts();
                if ui.checkbox(&mut enabled, "全局快捷键").changed() {
                    state.enable_shortcuts(ui.ctx(), enabled);
                }
                for label in state.shortcut_labels() {
                    ui.label(label);
                }
            });
            if let Some(recording) = &state.recording {
                card(ui, |ui| {
                    ui.strong(format!(
                        "已保存 MP4 · {}×{} · {}",
                        recording.width,
                        recording.height,
                        clock(recording.duration_ms / 1000)
                    ));
                    ui.horizontal_wrapped(|ui| {
                        let path = recording.path.display().to_string();
                        ui.add(egui::Label::new(&path).selectable(true));
                        if ui.button("复制路径").clicked() {
                            ui.ctx().copy_text(path);
                        }
                    });
                    if let Some(warning) = &recording.warning {
                        ui.colored_label(egui::Color32::DARK_RED, warning);
                    }
                });
            }
        });
    });
    if start && let Some((request, control)) = state.start(ui.ctx()) {
        return Some(Intent::command(Command::ScreenRecording {
            request: Box::new(request),
            control: Some(control),
        }));
    }
    action.map(|request| {
        Intent::command(Command::ScreenRecording {
            request: Box::new(request),
            control: None,
        })
    })
}

fn card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(egui::Color32::from_gray(251))
        .stroke(egui::Stroke::new(1., crate::theme::DIVIDER))
        .corner_radius(6)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

fn progress(ui: &mut Ui, state: &State) {
    let Some(control) = &state.control else {
        return;
    };
    match control.phase() {
        Phase::Preparing => {
            if ui
                .add_enabled(!control.stopping(), egui::Button::new("取消"))
                .clicked()
            {
                control.stop();
            }
        }
        Phase::Recording(timer) => {
            let paused = timer.paused();
            if ui
                .add_enabled(
                    !control.stopping(),
                    egui::Button::new(if paused {
                        "继续录制"
                    } else {
                        "暂停录制"
                    }),
                )
                .clicked()
            {
                control.toggle_pause();
            }
            if ui
                .add_enabled(!control.stopping(), egui::Button::new("停止并保存"))
                .clicked()
            {
                control.stop();
            }
            if !paused {
                ui.ctx().request_repaint_after(Duration::from_millis(250));
            }
        }
        Phase::Finalizing => {}
    }
}

fn sources(ui: &mut Ui, state: &mut State) {
    let Some(sources) = &state.sources else {
        return;
    };
    if sources.system_picker {
        ui.label("窗口或全屏由系统弹窗选择");
        return;
    }
    ui.horizontal(|ui| {
        ui.selectable_value(&mut state.mode, Mode::Display, "全屏");
        ui.selectable_value(&mut state.mode, Mode::Window, "窗口");
    });
    match state.mode {
        Mode::Display => {
            let label = sources
                .displays
                .iter()
                .find(|entry| entry.target == state.display)
                .map_or("默认屏幕", |entry| entry.label.as_str());
            egui::ComboBox::from_id_salt("recording-display")
                .selected_text(label)
                .width(ui.available_width().min(320.))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.display, Target::PrimaryDisplay, "默认屏幕");
                    for source in &sources.displays {
                        ui.selectable_value(
                            &mut state.display,
                            source.target.clone(),
                            &source.label,
                        );
                    }
                });
        }
        Mode::Window => {
            let label = sources
                .windows
                .iter()
                .find(|entry| Some(&entry.target) == state.window.as_ref())
                .map_or("请选择窗口", |entry| entry.label.as_str());
            egui::ComboBox::from_id_salt("recording-window")
                .selected_text(label)
                .width(ui.available_width().min(320.))
                .show_ui(ui, |ui| {
                    for source in &sources.windows {
                        ui.selectable_value(
                            &mut state.window,
                            Some(source.target.clone()),
                            &source.label,
                        );
                    }
                    if sources.windows.is_empty() {
                        ui.label("暂无可录制窗口");
                    }
                });
        }
    }
}

fn directory(ui: &mut Ui, state: &mut State, busy: bool) {
    let width = ui.available_width();
    let input_width = if width >= 360. { width - 174. } else { width };
    ui.horizontal_wrapped(|ui| {
        let id = state.directory_editor.prepare(ui, "recording-directory");
        if ui
            .add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut state.directory)
                    .id(id)
                    .char_limit(32_767)
                    .desired_width(input_width),
            )
            .changed()
            && let Some(snapshot) = &mut state.snapshot
        {
            snapshot.settings.directory = state.directory.as_str().into();
            state.notice = None;
            state.directory_error = None;
            state.directory_editor.trim(ui.ctx());
        }
        if ui
            .add_enabled(
                !busy && state.can_choose_directory(),
                egui::Button::new("浏览…"),
            )
            .clicked()
        {
            state.choose_directory(ui.ctx());
        }
        if ui
            .add_enabled(state.can_open_directory(), egui::Button::new("打开目录"))
            .clicked()
        {
            state.open_directory(ui.ctx());
        }
    });
    if let Some(error) = &state.directory_error {
        ui.colored_label(egui::Color32::DARK_RED, error);
    }
}

fn settings(ui: &mut Ui, settings: &mut Settings) -> bool {
    let before = (settings.resolution, settings.fps, settings.bitrate_kbps);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 20.;
        ui.vertical(|ui| {
            ui.label("清晰度");
            let resolutions = [
                (Resolution::Original, "原始分辨率（最高 4K）"),
                (Resolution::P720, "720p"),
                (Resolution::P1080, "1080p"),
                (Resolution::P1440, "1440p"),
                (Resolution::P2160, "2160p · 4K"),
            ];
            let label = resolutions
                .iter()
                .find(|(value, _)| *value == settings.resolution)
                .map_or("1080p", |(_, label)| *label);
            egui::ComboBox::from_id_salt("recording-resolution")
                .selected_text(label)
                .width(158.)
                .show_ui(ui, |ui| {
                    for (value, label) in resolutions {
                        ui.selectable_value(&mut settings.resolution, value, label);
                    }
                });
        });
        ui.vertical(|ui| {
            ui.label("目标码率");
            ui.add(
                egui::DragValue::new(&mut settings.bitrate_kbps)
                    .range(MIN_BITRATE..=MAX_BITRATE)
                    .speed(25)
                    .suffix(" kbps"),
            );
        });
        ui.vertical(|ui| {
            ui.label("最高帧率");
            ui.add(
                egui::DragValue::new(&mut settings.fps)
                    .range(1..=MAX_FPS)
                    .suffix(" FPS"),
            );
        });
        ui.vertical(|ui| {
            ui.label("输出格式");
            ui.label("MP4 · H.264");
        });
    });
    before != (settings.resolution, settings.fps, settings.bitrate_kbps)
}

fn clock(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

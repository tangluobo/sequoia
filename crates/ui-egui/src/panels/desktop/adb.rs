use super::*;
use std::time::{Duration, Instant};
use tomato_services::remote_desktop::ADB_PASTE_LIMIT;

const CLIPBOARD_EMPTY: &str = "未读取到剪贴板文字，请复制文字后重试";

fn windows_paste_key(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key {
        key: egui::Key::V,
        modifiers,
        ..
    } if modifiers.ctrl && !modifiers.alt)
}
pub(super) fn render(
    ui: &mut Ui,
    connection: &mut tomato_core::Connection,
    session: &mut Option<tomato_services::remote_desktop::DesktopSession>,
    view: &mut crate::tabs::desktop::DesktopView,
    id: &str,
    error: &mut Option<String>,
) -> Option<Intent> {
    use crate::tabs::desktop::apk::Source;
    let drop_bounds = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    view.apk_install.poll();
    if let Some(session) = session.as_ref() {
        session.apply_adb_settings(connection);
    }
    let status = session
        .as_ref()
        .map(|s| s.status())
        .unwrap_or(Status::Closed);
    let old_size = view.size;
    let video_format = crate::gpu_video::format(ui.ctx());
    if let Some(session) = session.as_ref() {
        session.set_yuv_output(video_format.is_some());
    }
    if let Some(frame) =
        video_format.and_then(|_| session.as_ref().and_then(|s| s.take_yuv_snapshot()))
    {
        view.size = [frame.width, frame.height];
        if let Some(format) = video_format {
            if let Some(video) = &mut view.video {
                video.update(frame);
            } else {
                view.video = Some(crate::gpu_video::Video::new(frame, format));
                view.needs_focus = true;
            }
            view.texture = None;
        }
    }
    if let Some(frame) = session.as_ref().and_then(|s| s.take_rgba_frame()) {
        super::frame::upload_rgba(ui.ctx(), view, id, frame);
    } else if let Some(frame) = session.as_ref().and_then(|s| s.take_frame()) {
        super::frame::upload(ui.ctx(), view, id, frame);
    }
    if old_size != view.size {
        view.queue_inputs([Input::Resize {
            width: view.size[0],
            height: view.size[1],
        }]);
    }
    let detached = view.window.is_some();
    let mut connection_status = match &status {
        Status::Ready => format!(
            "{} · {}×{}",
            session
                .as_ref()
                .map(|s| s.desktop_name())
                .unwrap_or_default(),
            view.size[0],
            view.size[1]
        ),
        Status::Failed(error) => format!("连接失败：{error}"),
        Status::Closed => "已断开".into(),
        _ => "正在连接…".into(),
    };
    ui.spacing_mut().item_spacing = egui::vec2(4., 0.);
    ui.spacing_mut().button_padding = egui::vec2(6., 3.);
    ui.spacing_mut().interact_size.y = 24.;
    let mut reconnect = false;
    let mut configure = false;
    let mut disconnect = false;
    let mut toggle_window = false;
    let mut pick_apk = false;
    let mut paste = false;
    let mut key = None;
    egui::Frame::new()
        .fill(Color32::from_gray(245))
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt(("adb-toolbar", id))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        toggle_window = ui
                            .button(if view.window.is_some() { "返回标签" } else { "独立窗口" })
                            .clicked();
                        pick_apk = ui
                            .add_enabled(
                                status == Status::Ready && !view.apk_install.busy(),
                                egui::Button::new("远程安装"),
                            )
                            .on_hover_text("选择 APK 安装，也可将 APK 拖入远程窗口")
                            .clicked();
                        if detached {
                            ui.label(RichText::new(&connection_status).size(12.));
                        }
                        reconnect = ui.button("重新连接").clicked();
                        disconnect = ui.button("断开").clicked();
                        if ui
                            .selectable_label(
                                connection.text("adbDisplayMode") != "PNG",
                                "流畅视频",
                            )
                            .clicked()
                        {
                            connection.set("adbDisplayMode", "H264");
                            configure = true;
                        }
                        if ui
                            .selectable_label(
                                connection.text("adbDisplayMode") == "PNG",
                                "稳定截图",
                            )
                            .clicked()
                        {
                            connection.set("adbDisplayMode", "PNG");
                            configure = true;
                        }
                        use tomato_services::remote_desktop::AdbVideoQuality;
                        let mut quality = AdbVideoQuality::from_connection(connection);
                        let mut selected = false;
                        egui::ComboBox::from_id_salt(("adb-quality", id))
                            .width(100.)
                            .selected_text(quality.label())
                            .show_ui(ui, |ui| {
                                for preset in AdbVideoQuality::ALL {
                                    selected |= ui.selectable_value(&mut quality, preset, preset.label()).clicked();
                                }
                            })
                            .response
                            .on_hover_text("高清：长边最多 1920、24 Mbps；超清：2560、24 Mbps；原生：设备分辨率、32 Mbps。均保留 60 FPS 上限，设备及网络决定实际帧率。选择后自动重连，重新选择当前档位也会应用其新参数。");
                        if selected {
                            quality.apply(connection);
                            connection.set("adbDisplayMode", "H264");
                            configure = true;
                        }
                        if let Some(stats) = session.as_ref().and_then(|s| s.adb_video_stats()) {
                            let stats = if stats.frames_per_second > 0. {
                                format!("{} · {:.0} FPS", stats.mode, stats.frames_per_second)
                            } else {
                                stats.mode.into()
                            };
                            if detached {
                                ui.label(RichText::new(stats).size(12.));
                            } else {
                                connection_status.push_str(" · ");
                                connection_status.push_str(&stats);
                            }
                        }
                        for (label, code) in [
                            ("↩ 返回", 4),
                            ("⌂ Home", 3),
                            ("▣ 最近任务", 187),
                            ("⏻ 电源", 26),
                            ("音量−", 25),
                            ("音量+", 24),
                        ] {
                            if ui
                                .add_enabled(status == Status::Ready, egui::Button::new(label))
                                .clicked()
                            {
                                key = Some(code);
                            }
                        }
                        paste = ui
                            .add_enabled(status == Status::Ready, egui::Button::new("粘贴"))
                            .on_hover_text("将电脑剪贴板中的文字粘贴到设备当前输入框")
                            .clicked();
                    });
                });
        });
    if disconnect {
        *session = None;
        view.reset_vnc_input();
    }
    if reconnect {
        return Some(Intent::ConnectDesktop);
    }
    if toggle_window {
        return Some(Intent::ToggleAdbWindow);
    }
    if configure {
        if let Some(session) = session.as_ref() {
            if let Err(problem) = session.reconfigure_adb(connection) {
                *error = Some(problem.to_string());
            }
        } else {
            return Some(Intent::ConnectDesktop);
        }
    }
    if pick_apk {
        view.apk_install
            .start(ui.ctx(), id, session.as_ref(), Source::Picker);
    }
    view.apk_install
        .receive_drop(ui, id, drop_bounds, session.as_ref());
    if detached {
        view.apk_install.show_feedback(ui);
        if let Some(error) = error.as_deref() {
            ui.add(egui::Label::new(RichText::new(error).color(Color32::DARK_RED)).truncate())
                .on_hover_text(error);
        }
    } else {
        let feedback = view.apk_install.feedback_text();
        let (message, failed) = error.as_deref().map_or_else(
            || {
                feedback.as_ref().map_or(
                    (
                        connection_status.as_str(),
                        matches!(status, Status::Failed(_)),
                    ),
                    |(text, failed)| (text.as_str(), *failed),
                )
            },
            |error| (error, true),
        );
        crate::panels::status::bottom(ui, message, failed);
    }
    let bounds = ui.available_rect_before_wrap();
    ui.painter().rect_filled(bounds, 0, Color32::from_gray(22));
    let (rect, response) = if view.texture.is_some() || view.video.is_some() {
        super::vnc::surface(ui, bounds, view)
    } else {
        (
            bounds,
            ui.interact(
                bounds,
                ui.make_persistent_id("adb-empty"),
                egui::Sense::click(),
            ),
        )
    };
    if detached && view.texture.is_none() && view.video.is_none() {
        ui.painter().text(
            bounds.center(),
            egui::Align2::CENTER_CENTER,
            "等待设备画面",
            egui::FontId::proportional(14.),
            Color32::LIGHT_GRAY,
        );
    }
    let mut queued = Vec::new();
    let outside_press = ui.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|point| !response.interact_rect.contains(point))
    });
    if outside_press || status != Status::Ready {
        view.adb_paste_requested = None;
        #[cfg(windows)]
        {
            view.adb_windows_clipboard = None;
        }
    }
    if !ui.input(|i| i.focused) || outside_press {
        view.focused = false;
        super::keyboard::release(view, &mut |input| queued.push(input));
    }
    if let Some(_session) = session.as_ref().filter(|s| s.status() == Status::Ready) {
        #[cfg(windows)]
        let windows_reader = crate::tabs::desktop::windows_adb_clipboard(ui.ctx());
        #[cfg(windows)]
        let windows_clipboard = windows_reader.is_some();
        #[cfg(not(windows))]
        let windows_clipboard = false;
        if let Some(code) = key {
            queued.push(Input::AndroidKey(code));
        }
        if paste || response.clicked() || response.drag_started() {
            view.focused = true;
            response.request_focus();
        }
        if paste && !windows_clipboard {
            if error.as_deref() == Some(CLIPBOARD_EMPTY) {
                *error = None;
            }
            view.adb_paste_requested = Some(Instant::now());
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        let size = view.size;
        let point = |p: egui::Pos2| {
            (
                ((p.x - rect.left()) / rect.width() * f32::from(size[0]))
                    .clamp(0., f32::from(size[0].saturating_sub(1))) as u16,
                ((p.y - rect.top()) / rect.height() * f32::from(size[1]))
                    .clamp(0., f32::from(size[1].saturating_sub(1))) as u16,
            )
        };
        let (events, overlong) = ui.input(|input| {
            let mut events = Vec::new();
            let mut overlong = false;
            for event in &input.events {
                match event {
                    egui::Event::Text(text)
                    | egui::Event::Paste(text)
                    | egui::Event::Ime(egui::ImeEvent::Commit(text))
                        if text.chars().take(ADB_PASTE_LIMIT + 1).count() > ADB_PASTE_LIMIT =>
                    {
                        overlong = true;
                    }
                    _ => events.push(event.clone()),
                }
            }
            (events, overlong)
        });
        if overlong {
            view.adb_paste_requested = None;
            *error = Some(format!(
                "ADB 每次最多粘贴 {ADB_PASTE_LIMIT} 字符，请分段粘贴"
            ));
            ui.ctx().request_repaint();
        }
        let windows_paste = windows_clipboard
            && (paste
                || view.focused
                    && events.iter().any(|event| {
                        windows_paste_key(event)
                            && matches!(
                                event,
                                egui::Event::Key {
                                    pressed: true,
                                    repeat: false,
                                    ..
                                }
                            )
                    }));
        #[cfg(windows)]
        if let Some(read_clipboard) = windows_reader {
            use tokio::sync::oneshot::error::TryRecvError;
            if let Some(reader) = &mut view.adb_windows_clipboard {
                match reader.try_recv() {
                    Ok(Ok(text)) => {
                        view.adb_windows_clipboard = None;
                        view.composition.clear();
                        queued.push(Input::AdbPaste(text.into()));
                    }
                    Ok(Err(failure)) => {
                        view.adb_windows_clipboard = None;
                        *error = Some(format!("ADB 粘贴失败：{failure:#}"));
                        ui.ctx().request_repaint();
                    }
                    Err(TryRecvError::Closed) => {
                        view.adb_windows_clipboard = None;
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }
            if windows_paste && view.adb_windows_clipboard.is_none() {
                if error
                    .as_deref()
                    .is_some_and(|message| message.starts_with("ADB 粘贴失败"))
                {
                    *error = None;
                }
                view.adb_windows_clipboard = Some(read_clipboard(_session, ui.ctx()));
            }
        }
        for event in events {
            if view.pending.len() + queued.len() > 8192 {
                *error = Some("ADB 输入队列繁忙，请等待后再输入".into());
                continue;
            }
            match event {
                egui::Event::Paste(_) if windows_paste => {}
                key if windows_clipboard && windows_paste_key(&key) => {}
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } if rect.contains(pos) || (!pressed && view.buttons != 0) => {
                    let b = match button {
                        egui::PointerButton::Primary => 1,
                        egui::PointerButton::Secondary => 2,
                        _ => continue,
                    };
                    let (x, y) = point(pos);
                    view.position = Some((x, y));
                    if pressed {
                        view.buttons |= 1 << b;
                        view.focused = true;
                    } else {
                        view.buttons &= !(1 << b);
                    }
                    queued.push(Input::Pointer {
                        x,
                        y,
                        button: Some(b),
                        down: pressed,
                        wheel: 0,
                    });
                }
                egui::Event::PointerMoved(pos) if view.buttons & (1 << 1) != 0 => {
                    let (x, y) = point(pos);
                    view.position = Some((x, y));
                    queued.push(Input::Pointer {
                        x,
                        y,
                        button: None,
                        down: false,
                        wheel: 0,
                    });
                }
                egui::Event::MouseWheel { delta, .. } if response.hovered() => {
                    let p = response.hover_pos().unwrap_or(rect.center());
                    let (x, y) = point(p);
                    queued.push(Input::Pointer {
                        x,
                        y,
                        button: None,
                        down: false,
                        wheel: if delta.y > 0. { 120 } else { -120 },
                    });
                }
                egui::Event::Paste(text) if view.focused || view.adb_paste_requested.is_some() => {
                    view.adb_paste_requested = None;
                    if text.is_empty() {
                        continue;
                    }
                    if error.as_deref() == Some(CLIPBOARD_EMPTY) {
                        *error = None;
                    }
                    view.composition.clear();
                    queued.push(Input::AdbPaste(text.into()));
                }
                event if view.focused => super::keyboard::handle(event, view, &mut |input| {
                    queued.push(input);
                }),
                _ => {}
            }
        }
    }
    if let Some(started) = view.adb_paste_requested {
        let remaining = Duration::from_secs(1).saturating_sub(started.elapsed());
        if remaining.is_zero() {
            view.adb_paste_requested = None;
            *error = Some(CLIPBOARD_EMPTY.into());
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(remaining);
        }
    }
    view.queue_inputs(queued);
    if let Some(session) = session
        .as_ref()
        .filter(|session| session.status() == Status::Ready)
    {
        view.flush_inputs(session);
        if !view.pending.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(5));
        }
    }
    None
}

use super::*;
use crate::panels::transfer_progress::{self, Rate};
use std::time::Instant;
use tomato_services::terminal::ssh::zmodem::TransferState;

pub(crate) const HEIGHT: f32 = 23.;

pub(super) struct Footer<'a> {
    pub connection: &'a tomato_core::Connection,
    pub session: &'a tomato_services::terminal::Terminal,
    pub view: &'a mut crate::tabs::terminal::TerminalViewState,
    pub error: Option<&'a str>,
    pub status: &'a Status,
    pub transfer: &'a TransferState,
}

impl Footer<'_> {
    pub(super) fn draw(
        self,
        ui: &mut Ui,
        bar: egui::Rect,
        icons: &mut crate::icons::Icons,
        show_tools: bool,
        ai_open: Option<bool>,
    ) -> Option<Intent> {
        let Self {
            connection,
            session,
            view,
            error,
            status,
            transfer,
        } = self;
        let zmodem = zmodem_progress(ui.ctx(), transfer, &mut view.zmodem_rate);
        let upload = view
            .ssh
            .as_deref_mut()
            .and_then(|workspace| super::super::upload_ui::status(ui.ctx(), workspace));
        let progress = upload
            .as_deref()
            .map(|detail| ("SFTP 上传", detail))
            .or_else(|| {
                zmodem
                    .as_ref()
                    .map(|(label, detail)| (*label, detail.as_str()))
            });
        let tool_status = view.ssh.as_deref().map(tools::sidebar_status);
        let environment_error = session
            .environment_failed()
            .then_some("SSH 环境变量未全部设置");
        let toolbar_width = if show_tools && view.ssh.is_some() {
            tools::TOOLBAR_WIDTH
        } else if connection.kind() == "LOCAL_TERMINAL" {
            tools::TOOL_BUTTON_WIDTH
        } else {
            0.
        };
        render(
            ui,
            bar,
            connection,
            status,
            progress,
            (error.or(environment_error), tool_status.as_deref()),
            toolbar_width
                + if ai_open.is_some() {
                    tools::AI_BUTTON_WIDTH
                } else {
                    0.
                },
        );
        let ai_clicked = ai_open.is_some_and(|selected| {
            tools::ai_button(
                ui,
                egui::Rect::from_min_size(
                    egui::pos2(
                        bar.right() - toolbar_width - tools::AI_BUTTON_WIDTH,
                        bar.top(),
                    ),
                    egui::vec2(tools::AI_BUTTON_WIDTH, bar.height()),
                ),
                selected,
            )
        });
        if show_tools && let Some(workspace) = &mut view.ssh {
            tools::toolbar(ui, bar, workspace, icons, *status == Status::Ready);
        } else if connection.kind() == "LOCAL_TERMINAL" {
            tools::local_ports::toolbar(ui, bar, &mut view.local_ports, icons);
        }
        ai_clicked.then_some(Intent::SshAi)
    }
}

pub(crate) fn workspace_footer(
    ui: &mut Ui,
    tab: &mut Tab,
    icons: &mut crate::icons::Icons,
    show_tools: bool,
    ai_open: bool,
) -> Option<Intent> {
    let Panel::Terminal {
        connection,
        session,
        view,
        ..
    } = &mut tab.panel
    else {
        return None;
    };
    let status = session.status();
    let transfer = session.transfer_state();
    Footer {
        connection,
        session,
        view,
        error: tab.error.as_deref(),
        status: &status,
        transfer: &transfer,
    }
    .draw(ui, ui.max_rect(), icons, show_tools, Some(ai_open))
}

pub(super) fn zmodem_progress(
    ctx: &egui::Context,
    state: &TransferState,
    rate: &mut Option<(Instant, Rate)>,
) -> Option<(&'static str, String)> {
    if let TransferState::Active {
        upload,
        file,
        bytes,
        total,
        started,
    } = state
    {
        let label = if *upload {
            "ZModem 上传中"
        } else {
            "ZModem 下载中"
        };
        if file.is_empty() {
            return Some((label, "正在等待远端发送文件…".into()));
        }
        let (current, rate) = rate.get_or_insert_with(|| (*started, Rate::default()));
        if current != started {
            *current = *started;
            *rate = Rate::default();
        }
        let speed = rate.update(ctx, *bytes);
        let progress = transfer_progress::detail(*bytes, *total, speed);
        return Some((label, format!("{progress} · {file}")));
    }
    *rate = None;
    match state {
        TransferState::ChooseUpload => Some(("ZModem", "等待选择上传文件…".into())),
        TransferState::ChooseDirectory => Some(("ZModem", "等待选择保存目录…".into())),
        _ => None,
    }
}

pub(super) fn render(
    ui: &Ui,
    bar: egui::Rect,
    connection: &tomato_core::Connection,
    status: &Status,
    progress: Option<(&str, &str)>,
    (operation_error, tool_status): (Option<&str>, Option<&str>),
    toolbar_width: f32,
) {
    let painter = ui.painter();
    painter.rect_filled(bar, 0., Color32::from_rgb(255, 255, 251));
    painter.hline(
        bar.x_range(),
        bar.top(),
        egui::Stroke::new(1.0, Color32::from_gray(224)),
    );
    let (label, session_error) = match status {
        Status::Connecting => ("连接中…", None),
        Status::Ready => (progress.map_or("已连接", |(label, _)| label), None),
        Status::Authentication { .. } => ("等待认证", None),
        Status::Exited => ("已断开 · 按回车重连", None),
        Status::Failed(error) => ("未连接 · 按回车重连", Some(error.as_str())),
    };
    painter.circle_filled(
        egui::pos2(bar.left() + 14.0, bar.center().y),
        4.0,
        if *status == Status::Ready {
            Color32::from_rgb(76, 175, 80)
        } else {
            Color32::RED
        },
    );
    let right_padding = toolbar_width + 5.;
    let rect = egui::Rect::from_min_max(
        egui::pos2(bar.left() + 25., bar.top()),
        egui::pos2(bar.right() - right_padding, bar.bottom()),
    );
    if !rect.is_positive() {
        return;
    }
    let error = operation_error.or(session_error);
    let detail = error
        .or(progress
            .filter(|_| *status == Status::Ready)
            .map(|(_, detail)| detail))
        .or(tool_status.filter(|text| !text.is_empty()));
    let text = if let Some(detail) = detail {
        format!("{label}    {}", detail.lines().next().unwrap_or_default())
    } else if connection.kind() == "TN3270" {
        format!(
            "{label}    {}:{}    TN3270 · IBM 3278-2",
            connection.text("host"),
            connection.number("port")
        )
    } else {
        format!(
            "{label}    {}@{}:{}    UTF-8",
            connection.text("username"),
            connection.text("host"),
            connection.number("port")
        )
    };
    let color = if error.is_some() {
        Color32::from_rgb(180, 70, 40)
    } else {
        Color32::from_gray(51)
    };
    let line = egui::WidgetText::from(RichText::new(text).size(11.).color(color)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        rect.width(),
        egui::FontSelection::Default,
    );
    painter
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(
            egui::pos2(rect.left(), rect.center().y - line.size().y / 2.),
            line,
            color,
        );
    if let Some(detail) = detail {
        ui.interact(
            rect,
            ui.make_persistent_id("terminal-status-error"),
            egui::Sense::hover(),
        )
        .on_hover_text(detail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn terminal_rect(output: &egui::FullOutput) -> egui::Rect {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(30, 30, 30) => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("terminal background")
    }

    #[test]
    fn ssh_disconnect_details_stay_in_the_footer_and_terminal_does_not_move() -> anyhow::Result<()>
    {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
        let (disconnect, release) = tokio::sync::oneshot::channel();
        let mut connection = tomato_core::Connection::new("SSH");
        connection.set("host", "127.0.0.1");
        connection.set("port", u64::from(listener.local_addr()?.port()));
        connection.set("username", "fixture");
        let peer = runtime.spawn(async move {
            let (socket, _) = listener.accept().await?;
            let _ = release.await;
            drop(socket);
            Ok::<(), std::io::Error>(())
        });
        let mut tab = crate::tabs::create_tab(connection, Some(runtime.handle()))?;
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        fonts.families.insert(
            egui::FontFamily::Name("java-ui".into()),
            fonts.families[&egui::FontFamily::Proportional].clone(),
        );
        crate::font_assets::install(&ctx, fonts);
        crate::theme::install(&ctx);
        let mut icons = crate::icons::Icons::default();
        let mut frame = |tab: &mut Tab| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 700.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    crate::panels::render(ui, tab, &mut icons);
                },
            );
            out.textures_delta.clear();
            out
        };
        let before = terminal_rect(&frame(&mut tab));
        disconnect
            .send(())
            .expect("loopback peer is waiting to close");
        let Panel::Terminal { session, .. } = &mut tab.panel else {
            unreachable!()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let error = loop {
            if let Status::Failed(error) = session.status() {
                break error;
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "SSH did not observe the loopback disconnect"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        runtime.block_on(peer)??;
        for operation_error in [None, Some("重连失败：测试详情")] {
            tab.error = operation_error.map(str::to_owned);
            let output = frame(&mut tab);
            assert_eq!(terminal_rect(&output), before);
            let detail = operation_error.unwrap_or(error.lines().next().unwrap());
            let mut notices = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text.contains(detail) => Some(text),
                _ => None,
            });
            let notice = notices
                .next()
                .expect("disconnection detail in the status bar");
            assert!(notice.pos.y >= before.bottom());
            assert!(notice.galley.job.text.contains("按回车重连"));
            assert!(notices.next().is_none());
        }
        tab.error = None;
        let Panel::Terminal { view, .. } = &mut tab.panel else {
            unreachable!()
        };
        view.ssh = Some(Box::new(crate::tabs::ssh::Workspace::standalone_files(
            "ICON", "/root",
        )));
        let output = frame(&mut tab);
        let detail = error.lines().next().unwrap();
        let mut notices = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text.contains(detail) => Some(text.pos.y),
            _ => None,
        });
        assert!(notices.next().is_some_and(|y| y >= 670.));
        assert!(notices.next().is_none());
        Ok(())
    }
}

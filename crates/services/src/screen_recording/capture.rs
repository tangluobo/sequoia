use super::*;
use pinray::{
    CaptureEvent, CaptureSession, CaptureSource, PinrayError, SourceId, VideoCaptureTarget,
};

fn system_picker() -> bool {
    cfg!(target_os = "linux")
        && (std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE")
                .is_ok_and(|value| value.eq_ignore_ascii_case("wayland")))
}

pub(super) fn sources() -> Result<Sources> {
    if system_picker() {
        return Ok(Sources {
            system_picker: true,
            ..Sources::default()
        });
    }
    let mut sources = Sources::default();
    for source in pinray::enumerate_sources().context("读取可录制的屏幕和窗口失败")? {
        match source {
            CaptureSource::Display(display) => {
                let scale = if cfg!(target_os = "macos") {
                    u64::from(display.scale_factor_milli)
                } else {
                    1000
                };
                let width = u64::from(display.width) * scale / 1000;
                let height = u64::from(display.height) * scale / 1000;
                let primary = if display.is_primary {
                    " · 主屏幕"
                } else {
                    ""
                };
                sources.displays.push(Source {
                    target: Target::Display(display.id.0),
                    label: format!("{} · {width}×{height}{primary}", display.name),
                });
            }
            CaptureSource::Window(window) => {
                let label = match (window.app_name, window.title.trim()) {
                    (Some(app), title) if !title.is_empty() && title != app => {
                        format!("{title} · {app}")
                    }
                    (_, title) if !title.is_empty() => title.into(),
                    (Some(app), _) => app,
                    _ => "未命名窗口".into(),
                };
                sources.windows.push(Source {
                    target: Target::Window(window.id.0),
                    label,
                });
            }
            _ => {}
        }
    }
    ensure!(
        !sources.displays.is_empty() || !sources.windows.is_empty(),
        "找不到可录制的屏幕或窗口，请检查桌面会话和录屏权限"
    );
    Ok(sources)
}

pub(super) fn record(
    settings: &Settings,
    target: &Target,
    limit: Option<Duration>,
    control: &Control,
) -> Result<Reply> {
    if control.stopping() {
        return Ok(Reply::Cancelled);
    }
    let portal = system_picker();
    if portal {
        ensure!(
            matches!(target, Target::SystemPicker),
            "Wayland 需要通过系统弹窗选择录制来源"
        );
    } else {
        ensure!(
            !matches!(target, Target::SystemPicker),
            "请指定显示器或窗口作为录制来源"
        );
    }
    let target = match target {
        Target::PrimaryDisplay | Target::SystemPicker => {
            VideoCaptureTarget::Display(SourceId::new("auto"))
        }
        Target::Display(id) => VideoCaptureTarget::Display(SourceId::new(id)),
        Target::Window(id) => VideoCaptureTarget::Window(SourceId::new(id)),
    };
    let session = CaptureSession::builder()
        .video_target(target)
        .frame_rate(Some(settings.fps))
        .queue_depth(2)
        .build();
    if control.stopping()
        || (portal
            && matches!(&session, Err(PinrayError::Unsupported(reason)) if reason == "portal request cancelled by user"))
    {
        return Ok(Reply::Cancelled);
    }
    let mut session = session.context("无法打开录制来源，请检查系统权限或重新选择来源")?;
    let output = video::OutputFile::create(&settings.directory)?;
    session.start().context("启动系统屏幕捕获失败")?;
    let result = record_frames(&mut session, output, settings, limit, control);
    let stopped = session.stop();
    match result? {
        Reply::Saved(mut recording) => {
            if let Err(error) = stopped {
                recording
                    .warning
                    .get_or_insert_with(|| format!("关闭录制来源时发生错误：{error}"));
            }
            Ok(Reply::Saved(recording))
        }
        reply => Ok(reply),
    }
}

fn record_frames(
    session: &mut CaptureSession,
    output: video::OutputFile,
    settings: &Settings,
    limit: Option<Duration>,
    control: &Control,
) -> Result<Reply> {
    let first_frame_deadline = Instant::now() + Duration::from_secs(12);
    let first = loop {
        if control.stopping() {
            return Ok(Reply::Cancelled);
        }
        match session.next_event(Some(Duration::from_millis(100))) {
            Ok(CaptureEvent::Video(frame)) => break frame,
            Ok(CaptureEvent::End) => anyhow::bail!("录制来源在送出首帧前已关闭"),
            Ok(_) | Err(PinrayError::Timeout(_)) => {
                ensure!(
                    Instant::now() < first_frame_deadline,
                    "录制来源没有画面，请检查窗口是否已关闭或最小化"
                );
            }
            Err(error) => return Err(error).context("读取录制画面失败"),
        }
    };
    let first_timestamp = first.stream_time_ns;
    let started = Instant::now();
    let mut movie = video::Movie::new(output, settings, &first)?;
    movie.frame(&first, 0)?;
    drop(first);
    control.begin_recording(started);
    let mut warning = None;
    while !control.stopping()
        && matches!(control.phase(), Phase::Recording(clock)
            if limit.is_none_or(|limit| clock.elapsed() < limit))
    {
        match session.next_event(Some(Duration::from_millis(100))) {
            Ok(CaptureEvent::Video(frame)) => {
                let stream_elapsed = Duration::from_nanos(
                    frame.stream_time_ns.saturating_sub(first_timestamp).max(0) as u64,
                );
                if !control.stopping()
                    && let Phase::Recording(clock) = control.phase()
                    && let Some(timestamp) = clock.video_timestamp(stream_elapsed)
                    && limit.is_none_or(|limit| timestamp < limit)
                {
                    movie.frame(&frame, timestamp.as_millis() as u64)?;
                }
            }
            Ok(CaptureEvent::End) => {
                warning = Some("录制来源已关闭，已保存收到的画面".into());
                break;
            }
            Ok(_) | Err(PinrayError::Timeout(_)) => {}
            Err(error) => {
                warning = Some(format!("录制来源中断，已保存收到的画面：{error}"));
                break;
            }
        }
    }
    let elapsed = control.finalize();
    let elapsed = limit.map_or(elapsed, |limit| elapsed.min(limit));
    Ok(Reply::Saved(
        movie.finish(elapsed.as_millis() as u64, warning)?,
    ))
}

use super::*;
use tomato_services::screen_recording::{Control, Reply, Source, Sources, Target};

fn state(app: &mut TomatoApp) -> &mut crate::tabs::screen_recording::State {
    match &mut app.tabs[0].panel {
        Panel::Tool(tool) => tool.screen_recording.as_mut().unwrap(),
        _ => unreachable!(),
    }
}

#[test]
fn recording_tool_opens_from_new_connection_and_saves_settings_separately() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let config = directory.path().join("connections.json");
    let mut group = Connection::new("LOCAL_DIRECTORY");
    group.kind = None;
    group.name = "视频工具".into();
    Store {
        connections: vec![group.clone()],
        ..Default::default()
    }
    .save(&config)?;
    let before_add = std::fs::read(&config)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let ctx = egui::Context::default();
    let mut app = TomatoApp::with_repository(&ctx, runtime, ConnectionFileRepository::new(&config));
    app.new_connection_at(Some(group.id.clone()));
    app.collapsed.insert(group.id.clone());
    app.picker = Some(3);
    render_frame_with_events(&ctx, &mut app, vec![]);
    let picker = render_frame_with_events(&ctx, &mut app, vec![]);
    click_app(
        &ctx,
        &mut app,
        text_position(&picker, "屏幕录制").expect("screen recording tile"),
    );
    let draft = &mut app.dialog.as_mut().expect("saved tool form").draft;
    assert_eq!(draft.parent_id.as_deref(), Some(group.id.as_str()));
    assert_eq!(draft.text("toolType"), "screen_recording");
    draft.name = "桌面演示录制".into();
    assert_eq!(std::fs::read(&config)?, before_add);
    let dialog = render_frame_with_events(&ctx, &mut app, vec![]);
    click_app(
        &ctx,
        &mut app,
        text_position(&dialog, "确定").expect("save recording connection"),
    );
    assert_eq!(app.section, 0);
    assert!(app.picker.is_none() && app.dialog.is_none());
    assert!(!app.collapsed.contains(&group.id));
    let saved = Store::load(&config)?.connections.remove(1);
    assert_eq!(saved.parent_id.as_deref(), Some(group.id.as_str()));
    assert_eq!(saved.name, "桌面演示录制");
    assert_eq!(saved.text("toolType"), "screen_recording");
    assert_eq!(app.tabs[0].source_id, saved.id);
    let id = app.tabs[0].id.clone();
    app.close(&id);
    app.open_connection(saved);
    assert_eq!(app.tabs[0].title, "桌面演示录制");
    let original = std::fs::read(&config)?;
    // A headless fixture should never ask the OS for permission or capture a user window.
    state(&mut app).requested_sources = true;
    let second_display = Target::Display("fixture-display-2".into());
    state(&mut app).accept(Reply::Sources(Sources {
        displays: vec![Source {
            target: second_display.clone(),
            label: "第二屏幕 · 1920×1080".into(),
        }],
        windows: vec![Source {
            target: Target::Window("fixture-window".into()),
            label: "夹具窗口".into(),
        }],
        system_picker: false,
    }));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while state(&mut app).snapshot.is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "failed to load recording settings"
        );
        app.logic(&ctx);
        render_frame_with_events(&ctx, &mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let videos = directory.path().join("视频");
    let recording = state(&mut app);
    recording.display = second_display.clone();
    assert_eq!(recording.target(), Some(second_display));
    recording.snapshot.as_mut().unwrap().settings.directory = videos.clone();
    recording.snapshot.as_mut().unwrap().settings.bitrate_kbps = 4800;
    recording.directory = videos.display().to_string();
    assert!(!recording.has_shortcuts());
    let form = render_frame_with_events(&ctx, &mut app, vec![]);
    for label in [
        "第二屏幕 · 1920×1080",
        "窗口",
        "打开目录",
        "全局快捷键",
        "开始录制 Ctrl+Shift+F9",
        "暂停／继续 Ctrl+Shift+F10",
        "停止并保存 Ctrl+Shift+F11",
        "清晰度",
        "目标码率",
        "最高帧率",
        "开始录制",
    ] {
        assert!(text_position(&form, label).is_some(), "missing {label}");
    }
    click_app(
        &ctx,
        &mut app,
        text_position(&form, "保存设置").expect("save settings"),
    );
    while app.tabs[0].busy {
        assert!(
            std::time::Instant::now() < deadline,
            "failed to save recording settings"
        );
        app.logic(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.tabs[0].error.is_none());
    let settings: tomato_core::screen_recording::Settings =
        serde_json::from_slice(&std::fs::read(
            directory
                .path()
                .join(tomato_core::screen_recording::FILE_NAME),
        )?)?;
    assert_eq!(settings.directory, videos);
    assert_eq!(settings.bitrate_kbps, 4800);
    assert_eq!(std::fs::read(&config)?, original);

    // A regular file blocks directory creation, so this exercises the button
    // during a recording without opening the desktop file manager.
    let blocked = directory.path().join("not-a-directory");
    std::fs::write(&blocked, b"fixture")?;
    let recording = state(&mut app);
    recording.snapshot.as_mut().unwrap().settings.directory = blocked.clone();
    recording.directory = blocked.display().to_string();
    recording.control = Some(Control::new(|| {}));
    app.tabs[0].busy = true;
    let form = render_frame_with_events(&ctx, &mut app, vec![]);
    click_app(
        &ctx,
        &mut app,
        text_position(&form, "打开目录").expect("open directory while busy"),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while state(&mut app).directory_error.is_none() {
        assert!(std::time::Instant::now() < deadline, "missing folder error");
        render_frame_with_events(&ctx, &mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        state(&mut app)
            .directory_error
            .as_deref()
            .unwrap()
            .starts_with("无法创建录制保存目录")
    );
    assert!(app.tabs[0].busy);
    assert!(!state(&mut app).control.as_ref().unwrap().stopping());
    assert_eq!(std::fs::read(&blocked)?, b"fixture");
    Ok(())
}

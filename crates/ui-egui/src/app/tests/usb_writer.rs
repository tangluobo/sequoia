#![cfg(windows)]

use super::*;
use tomato_core::catalog::USB_WRITER;
use tomato_services::tools::usb_writer::Disk;

fn detected_disk() -> Disk {
    Disk {
        number: 91,
        path: "owned-test-device".into(),
        unique_id: "owned-test-id".into(),
        serial: "owned-test-serial".into(),
        name: "隔离 U 盘".into(),
        size: 8 * (1 << 30),
        sector_size: 512,
        letters: vec!["T".into()],
    }
}

fn finish_scan(ctx: &egui::Context, app: &mut TomatoApp, disks: Vec<Disk>) {
    assert_eq!(app.pending.len(), 1);
    let (&task, pending) = app.pending.iter().next().unwrap();
    assert_eq!(app.active.as_deref(), Some(pending.tab_id.as_str()));
    app.queue
        .deliver_for_test(task, Ok(Output::UsbDisks(disks)));
    app.logic(ctx);
    assert!(app.pending.is_empty());
}

fn select_detected_disk(ctx: &egui::Context, app: &mut TomatoApp) {
    let controls = render_frame_with_events(ctx, app, vec![]);
    click_app(
        ctx,
        app,
        text_position(&controls, "请选择 U 盘").expect("target selector"),
    );
    let targets = render_frame_with_events(ctx, app, vec![]);
    click_app(
        ctx,
        app,
        text_position(&targets, "磁盘 91 · 隔离 U 盘 · 8.0 GiB · T").expect("isolated target"),
    );
}

#[test]
fn usb_writer_opens_from_tools_and_can_cancel_without_creating_a_connection() -> anyhow::Result<()>
{
    let directory = tempfile::tempdir()?;
    let profile = directory.path().join("connections.json");
    let ctx = egui::Context::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut app =
        TomatoApp::with_repository(&ctx, runtime, ConnectionFileRepository::new(&profile));
    app.section = 1;
    render_frame_with_events(&ctx, &mut app, vec![]);
    let shell = render_frame_with_events(&ctx, &mut app, vec![]);
    click_app(
        &ctx,
        &mut app,
        text_position(&shell, USB_WRITER.1).expect("left tool entry"),
    );
    assert_eq!(app.tabs[0].source_id, "tool:usb_writer");
    render_frame_with_events(&ctx, &mut app, vec![]);
    finish_scan(&ctx, &mut app, vec![detected_disk()]);
    let mut narrow = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        },
        |ui| app.ui(ui),
    );
    narrow.textures_delta.clear();
    let windows = text_position(&narrow, "Windows UEFI").expect("Windows mode at narrow width");
    let raw = text_position(&narrow, "原始镜像（DD）").expect("DD mode at narrow width");
    assert!(windows.y < raw.y);
    let Panel::Tool(tool) = &mut app.tabs[0].panel else {
        unreachable!()
    };
    tool.usb_writer.as_mut().unwrap().config.image = r"D:\镜像\安装盘 64.iso".into();
    select_detected_disk(&ctx, &mut app);
    let controls = render_frame_with_events(&ctx, &mut app, vec![]);
    assert!(text_position(&controls, "添加到连接").is_none());
    let windows = text_position(&controls, "Windows UEFI").expect("Windows mode at normal width");
    let raw = text_position(&controls, "原始镜像（DD）").expect("DD mode at normal width");
    assert!((windows.y - raw.y).abs() < 1.0 && windows.x < raw.x);
    click_app(&ctx, &mut app, raw);
    click_app(
        &ctx,
        &mut app,
        text_position(&controls, "开始刻录").expect("write button"),
    );
    render_frame_with_events(&ctx, &mut app, vec![]);
    let confirmation = render_frame_with_events(&ctx, &mut app, vec![]);
    assert!(text_position(&confirmation, "确认清空并刻录 U 盘").is_some());
    assert!(app.pending.is_empty());
    click_app(
        &ctx,
        &mut app,
        text_position(&confirmation, "取消").expect("cancel write"),
    );
    assert!(app.pending.is_empty());
    assert!(Store::load(&profile)?.connections.is_empty());

    Ok(())
}

#[test]
fn new_usb_writer_is_added_to_its_folder_and_scans_on_open() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let profile = directory.path().join("connections.json");
    let mut folder = Connection::new("LOCAL_DIRECTORY");
    folder.kind = None;
    folder.name = "隔离工具目录".into();
    Store {
        connections: vec![folder.clone()],
        ..Default::default()
    }
    .save(&profile)?;
    let ctx = egui::Context::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut app =
        TomatoApp::with_repository(&ctx, runtime, ConnectionFileRepository::new(&profile));
    assert!(app.collapsed.contains(&folder.id));
    app.new_connection_at(Some(folder.id.clone()));
    app.picker = Some(3);
    render_frame_with_events(&ctx, &mut app, vec![]);
    let picker = render_frame_with_events(&ctx, &mut app, vec![]);
    click_app(
        &ctx,
        &mut app,
        text_position(&picker, USB_WRITER.1).expect("new connection tools tile"),
    );
    assert!(app.dialog.is_none() && app.picker.is_none());
    assert!(app.tabs.is_empty() && app.pending.is_empty());
    assert!(!app.collapsed.contains(&folder.id));
    let stored = Store::load(&profile)?;
    let node = &stored.connections[1];
    assert_eq!(node.text("toolType"), USB_WRITER.0);
    assert_eq!(node.name, USB_WRITER.1);
    assert_eq!(node.parent_id.as_deref(), Some(folder.id.as_str()));

    // Separate the tree gesture from the click in the picker.
    for _ in 0..40 {
        render_frame_with_events(&ctx, &mut app, vec![]);
    }
    let tree = render_frame_with_events(&ctx, &mut app, vec![]);
    let row = text_position(&tree, USB_WRITER.1).expect("new connection tree row");
    click_app(&ctx, &mut app, row);
    assert!(app.tabs.is_empty());
    assert_eq!(app.selected_connection.as_deref(), Some(node.id.as_str()));
    click_app(&ctx, &mut app, row);
    assert_eq!(app.tabs[0].source_id, node.id);
    let scanning = render_frame_with_events(&ctx, &mut app, vec![]);
    assert!(text_position(&scanning, "正在检测 U 盘…").is_some());
    finish_scan(&ctx, &mut app, Vec::new());
    let empty = render_frame_with_events(&ctx, &mut app, vec![]);
    assert!(text_position(&empty, "未检测到可用 U 盘").is_some());
    assert!(app.pending.is_empty());
    click_app(
        &ctx,
        &mut app,
        text_position(&empty, "刷新 U 盘").expect("refresh detected disks"),
    );
    finish_scan(&ctx, &mut app, vec![detected_disk()]);
    select_detected_disk(&ctx, &mut app);
    let selected = render_frame_with_events(&ctx, &mut app, vec![]);
    assert!(text_position(&selected, "磁盘 91 · 隔离 U 盘 · 8.0 GiB · T").is_some());
    assert!(app.pending.is_empty());
    Ok(())
}

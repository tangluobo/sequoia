#![cfg(windows)]

use super::*;
use tomato_core::catalog::{AUTO_KEYS, KEYBOARD_SYNC, MOUSE_SYNC};

#[test]
fn role_mode_shows_names_and_slots_without_game_labels() -> anyhow::Result<()> {
    use tomato_core::window_sync::automation::{Mode, Role, SLOT_COUNT};

    let directory = tempfile::tempdir()?;
    let ctx = egui::Context::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut app = TomatoApp::with_repository(
        &ctx,
        runtime,
        ConnectionFileRepository::new(directory.path().join("connections.json")),
    );
    app.open_tool(AUTO_KEYS.0, AUTO_KEYS.1);
    let tab = app
        .tabs
        .iter_mut()
        .find(|tab| tab.source_id == "tool:auto_keys")
        .unwrap();
    let tab_id = tab.id.clone();
    let Panel::Tool(tool) = &mut tab.panel else {
        unreachable!()
    };
    let settings = tool
        .window_sync
        .as_mut()
        .unwrap()
        .profile
        .automation
        .as_mut()
        .unwrap();
    settings.mode = Mode::Roles;
    let mut assigned = [false; SLOT_COUNT];
    assigned[0] = true;
    settings.set_role_slots(
        Role {
            game: "内部游戏名称不会显示".into(),
            name: "离线测试角色".into(),
        },
        assigned,
    );
    render_frame_with_events(&ctx, &mut app, vec![]);
    let output = render_frame_with_events(&ctx, &mut app, vec![]);
    assert!(text_position(&output, "离线测试角色").is_some());
    assert!(text_position(&output, "1 F1").is_some());
    assert!(text_position(&output, "内部游戏名称不会显示").is_none());
    app.close(&tab_id);
    app.open_tool(AUTO_KEYS.0, AUTO_KEYS.1);
    render_frame_with_events(&ctx, &mut app, vec![]);
    let restored = render_frame_with_events(&ctx, &mut app, vec![]);
    assert!(text_position(&restored, "离线测试角色").is_some());
    Ok(())
}

#[test]
fn window_sync_tools_open_from_the_sidebar_and_save_as_connections() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let profile = directory.path().join("connections.json");
    let ctx = egui::Context::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut app =
        TomatoApp::with_repository(&ctx, runtime, ConnectionFileRepository::new(&profile));
    for (kind, label) in [KEYBOARD_SYNC, MOUSE_SYNC, AUTO_KEYS] {
        app.section = 1;
        app.filter = if kind == AUTO_KEYS.0 {
            "自动"
        } else {
            "同步"
        }
        .into();
        render_frame_with_events(&ctx, &mut app, vec![]);
        let tools = render_frame_with_events(&ctx, &mut app, vec![]);
        click_app(
            &ctx,
            &mut app,
            text_position(&tools, label).expect("sidebar tool"),
        );
        let tab = app
            .tabs
            .iter()
            .find(|tab| Some(tab.id.as_str()) == app.active.as_deref())
            .unwrap();
        assert_eq!(tab.source_id, format!("tool:{kind}"));
        let Panel::Tool(tool) = &tab.panel else {
            unreachable!()
        };
        assert!(tool.window_sync.as_ref().is_some_and(|view| !view.saved));
        let standalone_id = tab.id.clone();
        app.close(&standalone_id);

        app.filter.clear();
        app.section = 0;
        app.new_connection_at(None);
        app.picker = Some(3);
        render_frame_with_events(&ctx, &mut app, vec![]);
        let picker = render_frame_with_events(&ctx, &mut app, vec![]);
        click_app(
            &ctx,
            &mut app,
            text_position(&picker, label).expect("connection tool tile"),
        );
        let dialog = app.dialog.as_mut().expect("tool connection settings");
        dialog.draft.name = format!("{label} 测试");
        dialog
            .draft
            .set("windowTitle", "Tomato-owned isolated test window 94D2");
        dialog.draft.set("windowSyncRight", false);
        let id = dialog.draft.id.clone();
        app.apply_connection_draft();
        let stored = Store::load(&profile)?;
        let connection = stored
            .connections
            .iter()
            .find(|connection| connection.id == id)
            .unwrap();
        assert_eq!(connection.text("toolType"), kind);
        assert_eq!(
            connection.text("windowTitle"),
            "Tomato-owned isolated test window 94D2"
        );
        assert_eq!(
            connection.options.get("windowSyncRight"),
            Some(&serde_json::Value::Bool(false))
        );
        let tab = app
            .tabs
            .iter()
            .find(|tab| tab.source_id == id)
            .expect("saved connection tab");
        let Panel::Tool(tool) = &tab.panel else {
            unreachable!()
        };
        assert!(tool.window_sync.as_ref().is_some_and(|view| view.saved));
    }
    Ok(())
}

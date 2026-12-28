use super::super::*;
use crate::theme;

fn frame(app: &mut TomatoApp, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
    let ctx = app.context.clone();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            events,
            ..Default::default()
        },
        |ui| app.ui(ui),
    );
    output.textures_delta.clear();
    output.shapes
}

fn click(app: &mut TomatoApp, pos: egui::Pos2) -> Vec<egui::epaint::ClippedShape> {
    for pressed in [true, false] {
        frame(
            app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
    frame(app, vec![egui::Event::PointerGone])
}

fn enter(modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn text_position(shapes: &[egui::epaint::ClippedShape], prefix: &str) -> Option<egui::Pos2> {
    shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.job.text.starts_with(prefix) => Some(text.pos),
        _ => None,
    })
}

fn ssh_fixture(
    app: &TomatoApp,
    dir: &std::path::Path,
    title: &str,
    output: &str,
) -> anyhow::Result<Tab> {
    // Reuse a local file transport to exercise the terminal view without dialing a host.
    let mut transport = Connection::new("LOCAL_DIRECTORY");
    transport.set("localDirectoryPath", dir.to_string_lossy().as_ref());
    let mut tab = tabs::create_tab(transport, Some(app.runtime.as_ref().unwrap().handle()))?;
    let Panel::Terminal {
        connection,
        parser,
        view,
        ..
    } = &mut tab.panel
    else {
        unreachable!("local file transport must use a terminal panel");
    };
    *connection = Connection::new("SSH");
    view.ssh = None;
    parser.process(output.as_bytes());
    tab.title = title.into();
    Ok(tab)
}

#[test]
fn header_filters_toggle_ssh_and_database_tabs_and_cloud_opens_from_navigation()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let ctx = egui::Context::default();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut app = TomatoApp::with_repository(
        &ctx,
        runtime,
        ConnectionFileRepository::new(dir.path().join("connections.json")),
    );
    app.settings.sidebar_visible = true;
    let terminal = ssh_fixture(&app, dir.path(), "SSH fixture", "")?;
    let ssh_id = terminal.id.clone();
    app.tabs.push(terminal);
    for (kind, title) in [
        ("SQLITE", "SQL fixture"),
        ("REDIS", "Redis fixture"),
        ("MONGODB", "Mongo fixture"),
        ("SPICE", "Desktop fixture"),
    ] {
        let connection = Connection::new(kind);
        if kind == "MONGODB" {
            app.mongo_collection(
                connection,
                tomato_services::mongo::Target {
                    database: "fixture".into(),
                    collection: "items".into(),
                },
            );
            if let Panel::Mongo { view, .. } = &mut app.tabs.last_mut().unwrap().panel {
                view.pending.clear();
            }
        } else {
            app.tabs.push(tabs::create_tab(connection, None)?);
        }
        app.tabs.last_mut().unwrap().title = title.into();
    }
    app.active = app.tabs.last().map(|tab| tab.id.clone());

    let initial = frame(&mut app, vec![]);
    let header = app.layout.header;
    let strip = egui::Rect::from_min_size(
        header.left_bottom(),
        egui::vec2(header.width(), theme::TAB_HEIGHT),
    );
    let ssh = egui::pos2(header.left() + 26.0, header.top() + 4.0);
    let database = egui::pos2(header.left() + 78.0, header.bottom() - 4.0);
    let selected = |shapes: &[egui::epaint::ClippedShape], point| {
        shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect)
                if rect.rect.contains(point)
                    && rect.rect.height() == theme::HEADER_HEIGHT
                    && rect.corner_radius == egui::CornerRadius::ZERO
                    && rect.fill == theme::TREE_SELECTED)
        })
    };
    let titles = |shapes: &[egui::epaint::ClippedShape]| {
        shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.job.text.ends_with(" fixture") && strip.contains(text.pos) =>
                {
                    Some(text.galley.job.text.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let all = [
        "SSH fixture",
        "SQL fixture",
        "Redis fixture",
        "Mongo fixture",
        "Desktop fixture",
    ];
    assert_eq!(titles(&initial), all);
    assert!(text_position(&initial, "广播命令").is_none());
    let ssh_only = click(&mut app, ssh);
    assert!(selected(&ssh_only, ssh));
    assert_eq!(titles(&ssh_only), ["SSH fixture"]);
    assert_eq!(app.active.as_ref(), Some(&ssh_id));
    let input = text_position(&ssh_only, "输入要广播的命令").expect("broadcast input");
    let status = text_position(&ssh_only, "广播命令").expect("broadcast status");
    assert!(status.y > input.y + 45.0);
    click(&mut app, input + egui::vec2(5.0, 5.0));
    frame(&mut app, vec![egui::Event::Text("pwd".into())]);
    let plain_enter = frame(&mut app, vec![enter(egui::Modifiers::NONE)]);
    assert!(plain_enter.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "pwd")
    }));
    frame(&mut app, vec![enter(egui::Modifiers::SHIFT)]);
    let multiline = frame(&mut app, vec![egui::Event::Text("ls -l".into())]);
    assert!(text_position(&multiline, "pwd\nls -l").is_some());

    let both = click(&mut app, database);
    assert!(selected(&both, ssh) && selected(&both, database));
    let highlight = egui::Rect::from_min_size(
        header.min,
        egui::vec2(2.0 * theme::HEADER_HEIGHT, theme::HEADER_HEIGHT),
    );
    let backgrounds = both
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect)
                if highlight.contains_rect(rect.rect)
                    && rect.rect.height() == highlight.height() =>
            {
                Some(rect)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(backgrounds.len(), 1);
    assert_eq!(backgrounds[0].rect, highlight);
    assert_eq!(backgrounds[0].fill, theme::TREE_SELECTED);
    assert!(backgrounds[0].stroke.is_empty());
    assert_eq!(titles(&both), all[..4]);
    assert!(text_position(&both, "广播命令").is_none());

    let database_only = click(&mut app, ssh);
    assert!(!selected(&database_only, ssh) && selected(&database_only, database));
    assert_eq!(titles(&database_only), all[1..4]);
    let sql = app.tabs[1].id.clone();
    assert_eq!(app.active.as_ref(), Some(&sql));
    app.close_tab_group(&sql, super::super::tab_closes::Side::All);
    assert_eq!(app.tabs.len(), 2);
    assert!(titles(&frame(&mut app, vec![])).is_empty());

    let cleared = click(&mut app, database);
    assert!(!selected(&cleared, database));
    assert_eq!(titles(&cleared), ["SSH fixture", "Desktop fixture"]);

    assert!(app.collaboration.is_none());
    let cloud = egui::pos2(app.layout.nav.center().x, app.layout.nav.top() + 295.0);
    click(&mut app, cloud);
    assert!(app.collaboration.is_some());
    assert_eq!(app.section, 0);
    Ok(())
}

#[test]
fn ssh_tiles_can_be_dragged_and_closed_from_their_headers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let ctx = egui::Context::default();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut app = TomatoApp::with_repository(
        &ctx,
        runtime,
        ConnectionFileRepository::new(dir.path().join("connections.json")),
    );
    app.settings.sidebar_visible = true;
    for (title, output) in [("SSH first", "甲"), ("SSH second", "乙")] {
        app.tabs.push(ssh_fixture(&app, dir.path(), title, output)?);
    }
    app.active = Some(app.tabs[0].id.clone());
    frame(&mut app, vec![]);
    let header = app.layout.header;
    let ssh = click(
        &mut app,
        egui::pos2(header.left() + 26.0, header.center().y),
    );
    assert!(text_position(&ssh, "甲").is_some());
    assert!(text_position(&ssh, "乙").is_none());
    let toggle = text_position(&ssh, "平铺 SSH 终端").expect("tile toggle");
    let tiled = click(&mut app, toggle + egui::vec2(5.0, 5.0));
    let first = text_position(&tiled, "甲").expect("first terminal output");
    let second = text_position(&tiled, "乙").expect("second terminal output");
    assert!(second.x > first.x);
    click(&mut app, second + egui::vec2(10.0, 5.0));
    assert_eq!(app.active.as_ref(), Some(&app.tabs[1].id));

    let first_id = app.tabs[0].id.clone();
    let second_id = app.tabs[1].id.clone();
    let left_title = text_position(&tiled, "SSH first").expect("left tile title");
    let right_title = text_position(&tiled, "SSH second").expect("right tile title");
    assert!(left_title.y < header.bottom() + theme::TAB_HEIGHT);
    assert_eq!(tiled.iter().filter(|shape| {
        matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "SSH first")
    }).count(), 1);
    let from = right_title + egui::vec2(12.0, 5.0);
    let to = left_title + egui::vec2(12.0, 5.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(from), button(from, true)],
    );
    frame(&mut app, vec![egui::Event::PointerMoved(to)]);
    frame(&mut app, vec![button(to, false)]);
    let swapped = frame(&mut app, vec![egui::Event::PointerGone]);
    assert_eq!(app.ssh_tile_order, [second_id, first_id.clone()]);
    let first = text_position(&swapped, "甲").expect("first terminal after dragging");
    let second = text_position(&swapped, "乙").expect("second terminal after dragging");
    assert!(second.x < first.x);

    let left_close = egui::pos2(right_title.x - 24.0, left_title.y + 5.0);
    let closed = click(&mut app, left_close);
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(app.tabs[0].id, first_id);
    assert!(text_position(&closed, "乙").is_none());
    let untiled = click(&mut app, toggle + egui::vec2(5.0, 5.0));
    assert!(text_position(&untiled, "甲").is_some());
    assert!(text_position(&untiled, "乙").is_none());
    Ok(())
}

#[test]
fn ssh_ai_keeps_single_chat_and_broadcast_chat_separate() -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    use tomato_core::ai_sql::settings::{Profile, Settings};

    let directory = tempfile::tempdir()?;
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(true);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let (observed, received) = std::sync::mpsc::channel();
    let server = runtime.spawn(async move {
        let router = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(
                move |headers: axum::http::HeaderMap,
                      axum::Json(request): axum::Json<serde_json::Value>| {
                    let observed = observed.clone();
                    async move {
                        let expected = match request["model"].as_str() {
                            Some("deepseek-fixture") => "Bearer fixture-deepseek-key",
                            Some("openai-fixture") => "Bearer fixture-openai-key",
                            _ => "unexpected model",
                        };
                        let authorized = headers
                            .get(axum::http::header::AUTHORIZATION)
                            .is_some_and(|key| key == expected);
                        let command = if request["messages"][1]["content"] == "重启测试服务" {
                            "systemctl restart fixture"
                        } else {
                            "du -sh *"
                        };
                        let _ = observed.send((request, authorized));
                        axum::Json(
                            serde_json::json!({"choices": [{"message": {"content": command}}]}),
                        )
                    }
                },
            ),
        );
        axum::serve(listener, router).await
    });
    let mut app = TomatoApp::with_repository(
        &ctx,
        runtime,
        ConnectionFileRepository::new(directory.path().join("connections.json")),
    );
    let profiles = [
        Profile::new(
            "OpenAI fixture".into(),
            &Settings {
                base: base.clone(),
                model: "openai-fixture".into(),
                key: "fixture-openai-key".into(),
                include_schema: false,
                timeout: 5,
            },
        ),
        Profile::new(
            "DeepSeek fixture".into(),
            &Settings {
                base,
                model: "deepseek-fixture".into(),
                key: "fixture-deepseek-key".into(),
                include_schema: false,
                timeout: 5,
            },
        ),
    ];
    Profile::store_all(&profiles, &mut app.settings)?;
    app.settings
        .extra
        .insert("aiDefaultModelId".into(), profiles[0].id.clone().into());
    let mut tab = ssh_fixture(&app, directory.path(), "SSH selected", "")?;
    if let Panel::Terminal { connection, .. } = &mut tab.panel {
        connection.set(
            super::super::session_config::AI_MODEL_ID,
            profiles[1].id.clone(),
        );
    }
    app.active = Some(tab.id.clone());
    app.tabs.push(tab);
    app.tabs
        .push(ssh_fixture(&app, directory.path(), "SSH other", "")?);

    let initial = frame(&mut app, vec![]);
    assert!(!app.tab_filters.is_active());
    assert!(text_position(&initial, "AI 群发").is_none());
    let ai = text_position(&initial, "AI").expect("AI entry in terminal status bar");
    let side = click(&mut app, ai + egui::vec2(4., 4.));
    assert!(!app.root_modal_open());
    let model = text_position(&side, "DeepSeek fixture").expect("session model");
    assert!(text_position(&side, "命令确认").is_none());
    let switch = ctx
        .read_response(egui::Id::new("ssh-ai-layout-toggle"))
        .expect("layout icon");
    assert!(switch.rect.right() < model.x && (switch.rect.center().y - model.y).abs() < 12.);
    for label in [
        "执行范围",
        "当前会话",
        "所有 SSH 会话",
        "AI 群发",
        "SSH AI 助手",
    ] {
        assert!(
            text_position(&side, label).is_none(),
            "unexpected label {label}"
        );
    }
    let terminal_rect = |shapes: &[egui::epaint::ClippedShape]| {
        shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(30, 30, 30) => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("terminal remains visible")
    };
    assert!(model.x > terminal_rect(&side).right());
    let footer = |shapes: &[egui::epaint::ClippedShape]| {
        shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(255, 255, 251) => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("SSH status bar")
    };
    assert_eq!(footer(&side), footer(&initial));
    assert!(text_position(&side, "上下布局").is_none());
    let selected = |shapes: &[egui::epaint::ClippedShape]| {
        let ai = text_position(shapes, "AI").expect("AI entry in terminal status bar");
        shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect)
                if rect.fill == theme::TREE_SELECTED && rect.rect.contains(ai))
        })
    };
    assert!(!selected(&initial));
    assert!(selected(&side));
    let input = text_position(&side, "输入需求").expect("chat composer");
    let send = text_position(&side, "发送").expect("send button");
    let history = side
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(246, 247, 246) => {
                Some(rect.rect.intersect(shape.clip_rect))
            }
            _ => None,
        })
        .expect("chat history background");
    let (editor, clip) = side
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect.stroke.width > 0.
                    && rect.rect.contains(input)
                    && input.y - rect.rect.top() < 10. =>
            {
                Some((rect.rect, shape.clip_rect))
            }
            _ => None,
        })
        .expect("chat input border");
    assert!(
        history.bottom() < model.y && model.y < editor.top(),
        "history {history:?}, model {model:?}, editor {editor:?}"
    );
    assert!(
        clip.top() < editor.top(),
        "clip {clip:?}, editor {editor:?}"
    );
    assert!(send.y > input.y + 85.);
    assert!(footer(&side).top() - send.y < 30.);
    let ai = text_position(&side, "AI").expect("open AI entry in terminal status bar");
    let closed = click(&mut app, ai + egui::vec2(4., 4.));
    assert!(text_position(&closed, "命令确认").is_none());
    assert!(!selected(&closed));
    let ai = text_position(&closed, "AI").expect("closed AI entry in terminal status bar");
    let reopened = click(&mut app, ai + egui::vec2(4., 4.));
    assert!(selected(&reopened));
    let switch = ctx
        .read_response(egui::Id::new("ssh-ai-layout-toggle"))
        .expect("layout icon");
    let bottom = click(&mut app, switch.rect.center());
    let model = text_position(&bottom, "DeepSeek fixture").expect("session model in bottom layout");
    assert!(model.y > terminal_rect(&bottom).bottom());
    assert_eq!(footer(&bottom), footer(&initial));
    assert!(text_position(&bottom, "发送").unwrap().y < footer(&bottom).top());
    assert!(selected(&bottom));
    let send_prompt = |app: &mut TomatoApp,
                       prompt: &str,
                       model: &str,
                       confirm: Option<&str>|
     -> anyhow::Result<()> {
        let current = frame(app, vec![]);
        let input = text_position(&current, "输入需求").expect("chat composer");
        click(app, input + egui::vec2(4., 4.));
        frame(app, vec![egui::Event::Text(prompt.into())]);
        frame(app, vec![enter(egui::Modifiers::NONE)]);
        frame(
            app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let (request, authorized) = received.recv_timeout(Duration::from_secs(5))?;
        assert!(authorized);
        assert_eq!(request["model"], model);
        assert_eq!(request["messages"][1]["content"], prompt);
        let expected = if confirm.is_some() {
            "systemctl restart fixture"
        } else {
            "du -sh *"
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let chat = frame(app, vec![]);
            let button = confirm.and_then(|label| text_position(&chat, label));
            if (button.is_some()
                || confirm.is_none() && text_position(&chat, "没有就绪的 SSH 会话").is_some())
                && let Some(command) = text_position(&chat, expected)
            {
                if let Some(button) = button {
                    assert!(command.y < button.y);
                } else {
                    assert!(text_position(&chat, "确认执行").is_none());
                    assert!(text_position(&chat, "确认群发至 0 个会话").is_none());
                }
                assert!(chat.iter().any(|shape| {
                        matches!(&shape.shape, egui::Shape::Rect(rect)
                            if rect.fill == Color32::from_rgb(225, 235, 247) && rect.rect.contains(command))
                    }));
                assert!(text_position(&chat, "常用只读诊断直接执行").is_none());
                break;
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "AI command bubble did not appear"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    };
    send_prompt(&mut app, "查看当前目录大小", "deepseek-fixture", None)?;
    send_prompt(
        &mut app,
        "重启测试服务",
        "deepseek-fixture",
        Some("确认执行"),
    )?;
    let bottom = frame(&mut app, vec![]);
    let ai = text_position(&bottom, "AI").expect("AI entry in terminal status bar");
    let closed = click(&mut app, ai + egui::vec2(4., 4.));
    assert!(text_position(&closed, "命令确认").is_none());
    assert!(!selected(&closed));
    let header = app.layout.header;
    let filter = egui::pos2(header.left() + 26., header.top() + 4.);
    let filtered = click(&mut app, filter);
    let broadcast = text_position(&filtered, "AI 群发").expect("AI entry in broadcast panel");
    let group = click(&mut app, broadcast + egui::vec2(4., 4.));
    assert!(app.ssh_broadcast_ai_open());
    assert!(text_position(&group, "默认 · OpenAI fixture").is_some());
    assert!(text_position(&group, "SSH AI 群发").is_none());
    assert!(text_position(&group, "查看当前目录大小").is_none());
    send_prompt(&mut app, "查看每台主机的目录大小", "openai-fixture", None)?;
    let closed = click(&mut app, filter);
    assert!(text_position(&closed, "AI 群发").is_none());
    assert!(text_position(&closed, "命令确认").is_none());
    assert_eq!(app.tabs.len(), 2);
    assert!(received.try_recv().is_err());
    server.abort();
    Ok(())
}

use super::*;

#[test]
fn ssh_pty_dimensions_stay_put_when_scrollback_appears() -> anyhow::Result<()> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut connection = tomato_core::Connection::new("SSH");
    connection.set("host", "127.0.0.1");
    connection.set("port", u64::from(listener.local_addr()?.port()));
    connection.set("username", "fixture");
    let mut tab = crate::tabs::create_tab(connection, Some(runtime.handle()))?;
    let context = egui::Context::default();
    let mut fonts = egui::FontDefinitions::default();
    fonts.families.insert(
        egui::FontFamily::Name("java-ui".into()),
        fonts.families[&egui::FontFamily::Proportional].clone(),
    );
    crate::font_assets::install(&context, fonts);
    crate::theme::install(&context);
    let mut icons = crate::icons::Icons::default();
    let mut frame = |tab: &mut Tab, width| {
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 500.),
                )),
                ..Default::default()
            },
            |ui| {
                render(ui, tab, &mut icons);
            },
        );
        output.textures_delta.clear();
        let Panel::Terminal { parser, .. } = &tab.panel else {
            unreachable!()
        };
        parser.screen().size()
    };
    let initial = frame(&mut tab, 1000.);
    let Panel::Terminal { parser, .. } = &mut tab.panel else {
        unreachable!()
    };
    parser.process(&b"[fixture ~]# \r\n".repeat(usize::from(initial.0) + 1));
    assert!(parser.screen().history_len() > 0);
    assert_eq!(
        frame(&mut tab, 1000.),
        initial,
        "first scrollback row resized the SSH terminal"
    );

    for switch in [b"\x1b[?1049h", b"\x1b[?1049l"] {
        let Panel::Terminal { parser, .. } = &mut tab.panel else {
            unreachable!()
        };
        parser.process(switch);
        assert_eq!(frame(&mut tab, 1000.), initial);
    }
    let smaller = frame(&mut tab, 900.);
    assert!(
        smaller.1 < initial.1,
        "actual window resize still changes columns"
    );
    let Panel::Terminal { parser, .. } = &mut tab.panel else {
        unreachable!()
    };
    parser.set_scrollback_limit(0);
    assert!(
        frame(&mut tab, 900.).1 > smaller.1,
        "disabled history frees the scrollbar width"
    );
    Ok(())
}

#[test]
fn terminal_tools_divider_draws_one_pixel_and_drags_from_beside_the_line() {
    use egui::{Event, PointerButton, Pos2, RawInput, Rect, ViewportId, ViewportInfo, pos2};

    for scale in [1.0_f32, 1.25, 1.5, 2.0] {
        let ctx = egui::Context::default();
        let bounds = Rect::from_min_max(Pos2::ZERO, pos2(800., 600.));
        let mut ratio = 0.703;
        let mut frame = |events| {
            let mut terminal = bounds;
            let mut panel = Rect::NOTHING;
            let mut input = RawInput {
                screen_rect: Some(bounds),
                events,
                ..Default::default()
            };
            input.viewports.insert(
                ViewportId::ROOT,
                ViewportInfo {
                    native_pixels_per_point: Some(scale),
                    ..Default::default()
                },
            );
            let mut output = ctx.run_ui(input, |ui| {
                terminal = bounds;
                panel = split_tools(ui, &mut terminal, &mut ratio);
            });
            output.textures_delta.clear();
            let separator = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == Color32::from_gray(229) => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("divider is painted");
            assert_eq!(separator.left(), terminal.right());
            assert_eq!(separator.right(), panel.left());
            assert!((separator.width() * scale - 1.0).abs() < 0.001);
            let pixel_x = separator.left() * scale;
            assert!((pixel_x - pixel_x.round()).abs() < 0.001);
            (separator, output.platform_output.cursor_icon)
        };
        let (divider, _) = frame(vec![]);
        let start = pos2(divider.left() + 2., divider.center().y);
        let (_, cursor) = frame(vec![Event::PointerMoved(start)]);
        assert_eq!(cursor, egui::CursorIcon::ResizeHorizontal);
        frame(vec![Event::PointerButton {
            pos: start,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }]);
        frame(vec![Event::PointerMoved(pos2(620., start.y))]);
        let (divider, _) = frame(vec![]);
        assert!((divider.left() - 620.).abs() < scale.recip());
    }
}

fn read(tab: &mut Tab) {
    let Panel::Terminal {
        session,
        parser,
        view,
        ..
    } = &mut tab.panel
    else {
        unreachable!()
    };
    while let Some(bytes) = session.try_read() {
        for reply in view.control.process(&bytes, parser).replies {
            session.write(&reply).unwrap();
        }
    }
}
fn wait(tab: &mut Tab, text: &str) {
    wait_until(tab, text, |contents| contents.contains(text));
}

fn wait_until(tab: &mut Tab, description: &str, ready: impl Fn(&str) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        read(tab);
        let Panel::Terminal { parser, .. } = &tab.panel else {
            unreachable!()
        };
        let contents = parser.screen().contents();
        if ready(&contents) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "fixture terminal did not produce {description}\n{contents}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn clipboard_actions_leave_the_terminal_ready_for_keyboard_input() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut connection = tomato_core::Connection::new("LOCAL_TERMINAL");
    connection.set("terminalType", "cmd");
    connection.set(
        "localDirectoryPath",
        directory.path().to_string_lossy().as_ref(),
    );
    let mut tab = crate::tabs::create_tab(connection, Some(runtime.handle()))?;
    let Panel::Terminal { session, .. } = &mut tab.panel else {
        unreachable!()
    };
    session.write("\x1b[1;1R")?;
    exercise_clipboard_actions(&mut tab);
    if let Panel::Terminal { session, .. } = tab.panel {
        runtime.block_on(session.shutdown());
    }
    Ok(())
}

#[test]
fn normal_enter_and_typing_reach_the_terminal_after_stale_ime_preedit() -> anyhow::Result<()> {
    use egui::{Event, ImeEvent, Key, Modifiers};

    let directory = tempfile::tempdir()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut connection = tomato_core::Connection::new("LOCAL_TERMINAL");
    connection.set("terminalType", "cmd");
    connection.set(
        "localDirectoryPath",
        directory.path().to_string_lossy().as_ref(),
    );
    let mut tab = crate::tabs::create_tab(connection, Some(runtime.handle()))?;
    wait(&mut tab, ">");
    let ctx = egui::Context::default();
    let mut icons = crate::icons::Icons::default();
    let mut frame = |tab: &mut Tab, events| {
        read(tab);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                render(ui, tab, &mut icons);
            },
        );
        output.textures_delta.clear();
    };
    let enter = |pressed| Event::Key {
        key: Key::Enter,
        physical_key: Some(Key::Enter),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    frame(&mut tab, vec![]);
    frame(&mut tab, vec![]);
    frame(
        &mut tab,
        vec![Event::Text("echo inactive-preedit-enter".into())],
    );
    frame(
        &mut tab,
        vec![Event::Ime(ImeEvent::Preedit {
            text: "old candidate".into(),
            active_range_chars: None,
        })],
    );
    frame(&mut tab, vec![enter(true), enter(false)]);
    frame(
        &mut tab,
        vec![
            Event::Text("echo follow-up-keyboard".into()),
            enter(true),
            enter(false),
        ],
    );
    wait_until(&mut tab, "commands after stale IME candidate", |content| {
        content.lines().any(|line| line == "inactive-preedit-enter")
            && content.lines().any(|line| line == "follow-up-keyboard")
    });
    let Panel::Terminal { session, view, .. } = tab.panel else {
        unreachable!()
    };
    assert!(view.composition.is_empty());
    runtime.block_on(session.shutdown());
    Ok(())
}

#[test]
fn held_enter_submits_only_once_in_a_windows_local_terminal() -> anyhow::Result<()> {
    use egui::{Event, Key, Modifiers};

    let directory = tempfile::tempdir()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut connection = tomato_core::Connection::new("LOCAL_TERMINAL");
    connection.set("terminalType", "cmd");
    connection.set(
        "localDirectoryPath",
        directory.path().to_string_lossy().as_ref(),
    );
    let mut tab = crate::tabs::create_tab(connection, Some(runtime.handle()))?;
    wait(&mut tab, ">");
    if let Panel::Terminal { session, .. } = &tab.panel {
        session.write("prompt REPEAT_FIXTURE$G$S\r")?;
    }
    let prompt = "REPEAT_FIXTURE>";
    let prompt_count = |contents: &str| {
        contents
            .lines()
            .filter(|line| line.starts_with(prompt))
            .count()
    };
    wait(&mut tab, prompt);

    let ctx = egui::Context::default();
    let mut icons = crate::icons::Icons::default();
    let mut frame = |tab: &mut Tab, events, focused| {
        read(tab);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                events,
                focused,
                ..Default::default()
            },
            |ui| {
                render(ui, tab, &mut icons);
            },
        );
        output.textures_delta.clear();
    };
    let key = |key, pressed, repeat| Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat,
        modifiers: Modifiers::NONE,
    };
    frame(&mut tab, vec![], true);
    frame(&mut tab, vec![], true);
    frame(
        &mut tab,
        vec![
            Event::Text("echo tomato-repeat-first".into()),
            key(Key::Enter, true, false),
        ],
        true,
    );
    for _ in 0..4 {
        frame(&mut tab, vec![key(Key::Enter, true, true); 4], true);
    }
    // winit can still report repeat when egui has cleared its keys on focus loss.
    frame(&mut tab, vec![Event::WindowFocused(false)], false);
    frame(
        &mut tab,
        vec![Event::WindowFocused(true), key(Key::Enter, true, true)],
        true,
    );
    wait_until(&mut tab, "first command output and prompt", |contents| {
        contents.lines().any(|line| line == "tomato-repeat-first")
            && contents.trim_end().ends_with(prompt)
    });
    frame(
        &mut tab,
        vec![
            key(Key::Enter, false, false),
            key(Key::Enter, true, false),
            key(Key::Enter, false, false),
        ],
        true,
    );
    // Wait for cmd to open a new input line after submitting the empty command.
    wait_until(&mut tab, "prompt after the empty command", |contents| {
        prompt_count(contents) >= 3 && contents.trim_end().ends_with(prompt)
    });
    frame(
        &mut tab,
        vec![Event::Text("echo tomato-repeat-secondXX".into())],
        true,
    );
    wait_until(&mut tab, "second command echo", |contents| {
        contents
            .trim_end()
            .ends_with("REPEAT_FIXTURE> echo tomato-repeat-secondXX")
    });
    frame(
        &mut tab,
        vec![
            key(Key::Backspace, true, false),
            key(Key::Backspace, true, true),
            key(Key::Backspace, false, false),
        ],
        true,
    );
    wait_until(
        &mut tab,
        "second command after repeating Backspace",
        |contents| {
            contents
                .trim_end()
                .ends_with("REPEAT_FIXTURE> echo tomato-repeat-second")
        },
    );
    frame(&mut tab, vec![key(Key::Enter, true, false)], true);
    wait_until(&mut tab, "second command output and prompt", |contents| {
        contents.lines().any(|line| line == "tomato-repeat-second")
            && contents.trim_end().ends_with(prompt)
    });
    let Panel::Terminal {
        parser, session, ..
    } = tab.panel
    else {
        unreachable!()
    };
    let contents = parser.screen().contents();
    assert!(contents.lines().any(|line| line == "tomato-repeat-first"));
    assert_eq!(prompt_count(&contents), 4, "{contents}");
    runtime.block_on(session.shutdown());
    Ok(())
}

#[test]
fn mouse_wheel_browses_local_history_in_shell_and_alternate_screen() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut connection = tomato_core::Connection::new("LOCAL_TERMINAL");
    connection.set("terminalType", "cmd");
    connection.set(
        "localDirectoryPath",
        directory.path().to_string_lossy().as_ref(),
    );
    let mut tab = crate::tabs::create_tab(connection, Some(runtime.handle()))?;
    let Panel::Terminal { session, .. } = &mut tab.panel else {
        unreachable!()
    };
    session.write("\x1b[1;1R")?;
    wait(&mut tab, ">");

    let ctx = egui::Context::default();
    let mut icons = crate::icons::Icons::default();
    let mut frame = |tab: &mut Tab, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                events,
                time: Some(ctx.input(|input| input.time) + 0.2),
                ..Default::default()
            },
            |ui| {
                render(ui, tab, &mut icons);
            },
        );
        output.textures_delta.clear();
    };
    frame(&mut tab, vec![]);
    if let Panel::Terminal { session, .. } = &mut tab.panel {
        session.write("for /L %i in (1,1,160) do @echo scroll-row-%i\r")?;
    }
    wait(&mut tab, "scroll-row-160");
    frame(
        &mut tab,
        vec![egui::Event::PointerMoved(egui::pos2(200., 200.))],
    );

    for alternate in [false, true] {
        let Panel::Terminal { parser, view, .. } = &mut tab.panel else {
            unreachable!()
        };
        if alternate {
            // Exercise the SSH input policy with a disposable local PTY.
            view.ssh_options = Some(Box::default());
            parser.enable_alternate_history();
            parser.process(b"\x1b[?1049h\x1b[?1h\x1b[?1000h\x1b[?1006h\x1b[5;1Heditor-live");
        }
        let cursor = parser.screen().cursor_position();
        frame(&mut tab, vec![]);
        for (delta, reading_history) in [(8., true), (-16., false)] {
            frame(
                &mut tab,
                vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Page,
                    delta: egui::vec2(0., delta),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            // Let the wheel movement settle before checking the end position.
            for _ in 0..12 {
                frame(&mut tab, vec![]);
            }
            let Panel::Terminal { parser, view, .. } = &tab.panel else {
                unreachable!()
            };
            let screen = parser.screen();
            assert_eq!(view.paused_output, reading_history);
            assert_eq!(screen.alternate_screen(), alternate);
            assert_eq!(screen.cursor_position(), cursor);
            let live = if alternate {
                "editor-live"
            } else {
                "scroll-row-160"
            };
            if reading_history {
                assert!(screen.scrollback() > usize::from(screen.size().0));
                assert!(screen.contents().contains("scroll-row-1"));
                assert!(!screen.contents().contains(live));
            } else {
                assert_eq!(screen.scrollback(), 0);
                assert!(screen.contents().contains(live));
            }
        }
    }
    if let Panel::Terminal { session, .. } = tab.panel {
        runtime.block_on(session.shutdown());
    }
    Ok(())
}

#[test]
fn local_status_bar_opens_ports_without_a_remote_session() -> anyhow::Result<()> {
    use egui::{Event, Modifiers, PointerButton};

    let directory = tempfile::tempdir()?;
    let mut connection = tomato_core::Connection::new("LOCAL_TERMINAL");
    connection.set("terminalType", "cmd");
    connection.set(
        "localDirectoryPath",
        directory.path().to_string_lossy().as_ref(),
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut tab = crate::tabs::create_tab(connection, Some(runtime.handle()))?;
    let fixture = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = fixture.local_addr()?.port().to_string();
    let ctx = egui::Context::default();
    let mut fonts = egui::FontDefinitions::default();
    fonts.families.insert(
        egui::FontFamily::Name("java-ui".into()),
        fonts.families[&egui::FontFamily::Proportional].clone(),
    );
    crate::font_assets::install(&ctx, fonts);
    crate::theme::install(&ctx);
    let mut icons = crate::icons::Icons::default();
    let mut frame = |tab: &mut Tab, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                render(ui, tab, &mut icons);
            },
        );
        output.textures_delta.clear();
        output
    };
    let click = |frame: &mut dyn FnMut(&mut Tab, Vec<Event>) -> egui::FullOutput, tab: &mut Tab| {
        let pos = egui::pos2(986., 688.);
        frame(tab, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                tab,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
    };
    frame(&mut tab, vec![]);
    click(&mut frame, &mut tab);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let output = frame(&mut tab, vec![]);
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "端口监听")
        }));
        let Panel::Terminal { view, .. } = &tab.panel else {
            unreachable!()
        };
        let state = view.local_ports.as_ref().expect("local ports");
        assert!(view.ssh.is_none() && state.shown);
        if !state.busy() {
            let snapshot = state
                .snapshot
                .as_ref()
                .unwrap_or_else(|| panic!("{:?}", state.notice));
            let row = snapshot
                .table
                .rows
                .iter()
                .position(|row| row[0] == "tcp" && row[2] == port)
                .expect("local TCP fixture");
            assert!(
                snapshot.targets[row].is_none(),
                "protect Tomato's current PID"
            );
            break;
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "local ports did not load"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    click(&mut frame, &mut tab);
    let Panel::Terminal { session, view, .. } = tab.panel else {
        unreachable!()
    };
    assert!(!view.local_ports.as_ref().unwrap().shown);
    runtime.block_on(session.shutdown());
    Ok(())
}

#[test]
#[ignore = "run from the disposable SSH workspace fixture with its isolated profile"]
fn clipboard_actions_deliver_follow_up_input_over_ssh() -> anyhow::Result<()> {
    let profile = std::env::var_os("TOMATO_DATA_DIR")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("Missing isolated fixture profile"))?;
    let mut store = tomato_core::Store::load(&profile.join("connections.json"))?;
    anyhow::ensure!(
        store.connections.len() == 1,
        "Expected one fixture connection"
    );
    let connection = store.connections.remove(0);
    anyhow::ensure!(
        connection.kind() == "SSH"
            && connection.name == "SSH 本地验收"
            && connection.text("username") == "fixture"
            && matches!(connection.text("host"), "" | "127.0.0.1"),
        "Expected an isolated loopback SSH fixture"
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut tab = crate::tabs::create_tab(connection, Some(runtime.handle()))?;
    wait(&mut tab, "fixture$");
    exercise_clipboard_actions(&mut tab);
    wait(&mut tab, "fixture$ fixtureafterpasted");
    wait(&mut tab, "typed");
    if let Panel::Terminal { session, .. } = tab.panel {
        runtime.block_on(session.shutdown());
    }
    Ok(())
}

fn exercise_clipboard_actions(tab: &mut Tab) {
    use egui::{Event, Key, Modifiers, PointerButton};

    let Panel::Terminal { view, .. } = &mut tab.panel else {
        unreachable!()
    };
    view.selection_snapshot = Some("fixture".into());

    let ctx = egui::Context::default();
    let mut icons = crate::icons::Icons::default();
    let mut frame = |mut events: Vec<Event>, modifiers| {
        events.insert(0, Event::ModifiersChanged(modifiers));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                events,
                time: Some(ctx.input(|i| i.time) + 0.2),
                ..Default::default()
            },
            |ui| {
                render(ui, tab, &mut icons);
            },
        );
        out.textures_delta.clear();
        out
    };
    let pointer = |pos, button, pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let click = |frame: &mut dyn FnMut(Vec<Event>, Modifiers) -> egui::FullOutput, pos, button| {
        frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        frame(vec![pointer(pos, button, true)], Modifiers::NONE);
        frame(vec![pointer(pos, button, false)], Modifiers::NONE)
    };
    let menu_origin = egui::pos2(200., 200.);
    let choose_menu_item = |frame: &mut dyn FnMut(Vec<Event>, Modifiers) -> egui::FullOutput,
                            label| {
        click(frame, menu_origin, PointerButton::Secondary);
        let menu = frame(vec![], Modifiers::NONE);
        let position = menu.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() / 2.)
            }
            _ => None,
        });
        click(
            frame,
            position.unwrap_or_else(|| panic!("missing menu item {label}")),
            PointerButton::Primary,
        )
    };

    let copied = choose_menu_item(&mut frame, "复制");
    assert!(copied.platform_output.ime.is_some());
    assert!(copied.platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text) if text == "fixture")
    }));
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let copied_by_key = frame(vec![Event::Copy], ctrl);
    assert!(
        copied_by_key
            .platform_output
            .commands
            .iter()
            .any(|command| {
                matches!(command, egui::OutputCommand::CopyText(text) if text == "fixture")
            })
    );
    assert!(
        choose_menu_item(&mut frame, "复制并粘贴")
            .platform_output
            .ime
            .is_some()
    );
    let follow_up = frame(vec![Event::Text("after".into())], Modifiers::NONE);
    assert!(follow_up.platform_output.ime.is_some());
    let requested = choose_menu_item(&mut frame, "粘贴");
    assert!(
        requested.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::RequestPaste)
    );
    assert!(requested.platform_output.ime.is_some());

    // The Windows backend emits semantic clipboard events; Shift may have been released by this frame.
    let pasted = frame(vec![Event::Paste("pasted".into())], ctrl);
    assert!(pasted.platform_output.ime.is_some());
    let entered = frame(
        vec![
            Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::Text("typed".into()),
        ],
        Modifiers::NONE,
    );
    assert!(entered.platform_output.ime.is_some());
    if let Panel::Terminal { view, .. } = &tab.panel {
        assert_eq!(view.input_line, "afterpastedtyped");
        assert!(!view.has_selection());
    }
}

#[test]
fn actual_local_clear_menu_preserves_the_pending_shell_command() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut c = tomato_core::Connection::new("LOCAL_TERMINAL");
    c.set("terminalType", "cmd");
    c.set(
        "localDirectoryPath",
        directory.path().to_string_lossy().as_ref(),
    );
    let mut tab = crate::tabs::create_tab(c, Some(runtime.handle()))?;
    if let Panel::Terminal { session, .. } = &mut tab.panel {
        session.write("\x1b[1;1R")?;
    }
    wait(&mut tab, ">");
    if let Panel::Terminal { session, .. } = &mut tab.panel {
        session.write("echo TOMATO_CLEAR_PENDING")?;
    }
    wait(&mut tab, "TOMATO_CLEAR_PENDING");
    let ctx = egui::Context::default();
    let mut icons = crate::icons::Icons::default();
    let mut frame = |events| {
        read(&mut tab);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                events,
                time: Some(ctx.input(|i| i.time) + 0.2),
                ..Default::default()
            },
            |ui| {
                render(ui, &mut tab, &mut icons);
            },
        );
        out.textures_delta.clear();
        out
    };
    frame(vec![]);
    frame(vec![]);
    let pos = egui::pos2(200., 200.);
    frame(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        }]);
    }
    let out = frame(vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == "清屏" => {
                Some(t.pos + t.galley.size() / 2.)
            }
            _ => None,
        })
        .unwrap();
    frame(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }]);
    }
    if let Panel::Terminal {
        parser,
        session,
        view,
        ..
    } = &mut tab.panel
    {
        assert!(parser.screen().contents().trim().is_empty());
        assert!(!view.has_selection());
        assert!(!view.paused_output);
        session.write("\r")?;
    }
    wait(&mut tab, "TOMATO_CLEAR_PENDING");
    if let Panel::Terminal { session, .. } = tab.panel {
        runtime.block_on(session.shutdown());
    }
    Ok(())
}

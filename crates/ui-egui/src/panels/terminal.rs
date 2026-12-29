pub(crate) mod graphics;
mod input;
#[cfg(all(test, windows))]
mod interaction_tests;
pub(crate) mod mouse;
mod paint;
mod selection;
pub(crate) mod status_bar;
pub(crate) mod tools;
mod viewport;
use super::*;
use egui::emath::GuiRounding as _;
use input::terminal_key;
use tomato_services::terminal::Status;

fn split_tools(ui: &Ui, terminal: &mut egui::Rect, ratio: &mut f32) -> egui::Rect {
    let scale = ui.pixels_per_point();
    let divider = (terminal.left() + terminal.width() * *ratio).round_to_pixels(scale);
    let right = (divider + scale.recip()).min(terminal.right());
    let panel = egui::Rect::from_min_max(egui::pos2(right, terminal.top()), terminal.max);
    let separator = egui::Rect::from_min_max(
        egui::pos2(divider, terminal.top()),
        egui::pos2(right, terminal.bottom()),
    );
    // Keep the drag target wider than the line without adding space to the layout.
    let mut grab = separator;
    grab.max.x = (divider + 3.).min(terminal.right());
    let response = ui
        .interact(
            grab,
            ui.make_persistent_id("ssh-split"),
            egui::Sense::drag(),
        )
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
    ui.painter()
        .rect_filled(separator, 0, Color32::from_gray(229));
    if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
        && terminal.width() > 0.
    {
        *ratio = ((pointer.x - terminal.left()) / terminal.width()).clamp(0.15, 0.85);
    }
    terminal.max.x = divider;
    panel
}

pub(super) fn render(
    ui: &mut Ui,
    tab: &mut Tab,
    icons: &mut crate::icons::Icons,
) -> Option<Intent> {
    render_terminal(ui, tab, icons, TerminalLayout::Tab, true, false)
}

pub(crate) fn render_workspace(
    ui: &mut Ui,
    tab: &mut Tab,
    icons: &mut crate::icons::Icons,
    workspace_footer: bool,
    ai_open: bool,
) -> Option<Intent> {
    render_terminal(
        ui,
        tab,
        icons,
        TerminalLayout::Tab,
        !workspace_footer,
        ai_open,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TerminalLayout {
    Tab,
    Tile { active: bool },
}

pub(crate) fn render_tile(
    ui: &mut Ui,
    tab: &mut Tab,
    icons: &mut crate::icons::Icons,
    active: bool,
    show_footer: bool,
) -> Option<Intent> {
    if !active {
        let opacity = ui.opacity();
        ui.disable();
        ui.set_opacity(opacity);
    }
    render_terminal(
        ui,
        tab,
        icons,
        TerminalLayout::Tile { active },
        show_footer,
        false,
    )
}

fn render_terminal(
    ui: &mut Ui,
    tab: &mut Tab,
    icons: &mut crate::icons::Icons,
    layout: TerminalLayout,
    show_footer: bool,
    ai_open: bool,
) -> Option<Intent> {
    let Panel::Terminal {
        connection,
        session,
        parser,
        view,
    } = &mut tab.panel
    else {
        return None;
    };
    let mut intent = None;
    let show_tools = layout == TerminalLayout::Tab;
    let interactive = layout != (TerminalLayout::Tile { active: false });
    let status = session.status();
    let transfer = session.transfer_state();
    let standalone = view.ssh.as_ref().is_some_and(|w| w.standalone.is_some());
    let windows_local = cfg!(windows) && connection.kind() == "LOCAL_TERMINAL";
    let ssh_terminal = !standalone && view.ssh_options.is_some();
    let alternate = parser.screen().alternate_screen();
    let mouse_mode = parser.screen().mouse_protocol_mode();
    let mouse_reporting =
        ssh_terminal && status == Status::Ready && mouse_mode != vt100::MouseProtocolMode::None;
    let shift = ui.input(|input| input.modifiers.shift);
    let scroll_locally = if alternate {
        ssh_terminal
    } else {
        !mouse_reporting || parser.screen().scrollback() > 0 || shift
    };
    let bounds = ui.available_rect_before_wrap();
    let footer_height = if show_footer { status_bar::HEIGHT } else { 0. };
    let mut terminal = egui::Rect::from_min_max(
        bounds.min,
        egui::pos2(
            bounds.right(),
            (bounds.bottom() - footer_height).max(bounds.top()),
        ),
    );
    if let Some(workspace) = &mut view.ssh {
        if interactive {
            tools::choose_transfer(session, workspace, &transfer);
        }
        if show_tools && !workspace.visible.is_empty() {
            let tool_rect = if standalone {
                terminal.max.x = bounds.left();
                bounds
            } else {
                split_tools(ui, &mut terminal, &mut workspace.ratio)
            };
            let error = if standalone {
                tab.error.as_deref().or(match &status {
                    Status::Failed(error) => Some(error.as_str()),
                    _ => None,
                })
            } else {
                None
            };
            intent = tools::render(ui, tool_rect, workspace, connection, icons, error);
        }
    }
    if show_tools
        && let Some(ports) = &mut view.local_ports
        && ports.shown
    {
        let tool_rect = split_tools(ui, &mut terminal, &mut ports.ratio);
        tools::local_ports::render(ui, tool_rect, ports, icons);
    }
    let scrollbar_visible = !standalone && !alternate && parser.screen().history_len() > 0;
    // Keep the PTY columns stable when the first row scrolls out of view or
    // the shell switches screens. Otherwise Readline receives SIGWINCH while typing.
    let reserve_scrollbar = scrollbar_visible
        || (!standalone && connection.kind() == "SSH" && parser.screen().scrollback_limit() > 0);
    let pty_width = terminal.width()
        - if reserve_scrollbar {
            viewport::SCROLLBAR_WIDTH
        } else {
            0.
        };
    if scrollbar_visible {
        let track = egui::Rect::from_min_max(
            egui::pos2(terminal.right() - viewport::SCROLLBAR_WIDTH, terminal.top()),
            terminal.max,
        );
        terminal.max.x = track.left();
        let old = parser.screen().scrollback();
        if viewport::scrollbar(ui, parser, track) {
            view.focused_once = false;
        }
        if old != parser.screen().scrollback() {
            view.paused_output = parser.screen().scrollback() > 0;
        }
    }
    let response = ui.interact(
        terminal,
        ui.make_persistent_id(("ssh-terminal", &tab.id)),
        egui::Sense::click_and_drag(),
    );
    ui.advance_cursor_after_rect(bounds);
    if response.clicked() || response.secondary_clicked() || response.drag_started() {
        view.focused_once = false;
    }
    let accepts_input = matches!(status, Status::Ready | Status::Exited | Status::Failed(_));
    input::focus_terminal(ui, &response, view, accepts_input, standalone);
    if !response.has_focus() {
        view.composition.clear();
    }
    if response.clicked() {
        view.clear_selection();
    }
    let font = crate::font_assets::terminal::font(ui.ctx(), view.font_size.unwrap_or(13.0));
    let cell_width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, 'M')).max(1.0);
    let height = (font.size + 5.).max(18.);
    parser.set_cell_pixel_height((height * ui.ctx().pixels_per_point()).round() as u16);
    let (rows, cols) = if connection.kind() == "TN3270" {
        tomato_services::terminal::TN3270_SIZE
    } else if let Some(size) = view
        .ssh_options
        .as_ref()
        .and_then(|options| options.terminal_type.fixed_size())
    {
        size
    } else {
        (
            ((terminal.height() / height) as u16).clamp(5, 200),
            ((pty_width / cell_width) as u16).clamp(20, 500),
        )
    };
    if parser.screen().size() != (rows, cols) {
        parser.set_size(rows, cols);
        if let Err(error) = session.resize(rows, cols)
            && status == Status::Ready
        {
            tab.error = Some(error.to_string());
        }
    }
    if !standalone && scroll_locally && response.hovered() {
        let delta = ui.input(|i| i.smooth_scroll_delta.y);
        if delta.abs() > 0.1 {
            let offset = parser.screen().scrollback();
            let lines = (delta.abs() / height).ceil() as usize;
            parser.set_scrollback(if delta > 0.0 {
                offset.saturating_add(lines)
            } else {
                offset.saturating_sub(lines)
            });
            view.paused_output = parser.screen().scrollback() > 0;
        }
    }
    let remote_mouse = mouse_reporting && parser.screen().scrollback() == 0;
    let local_mouse = !remote_mouse || shift;
    if local_mouse && response.is_pointer_button_down_on() {
        view.paused_output = true;
    }
    let coordinate = |position: egui::Pos2, screen: &vt100::Screen| {
        let row = ((position.y - terminal.top() - 2.) / height)
            .floor()
            .clamp(0.0, f32::from(rows - 1)) as u16;
        let rendition = screen.line_rendition(row);
        (
            row,
            ((position.x - terminal.left() - 2.) / paint::line_width(cell_width, rendition))
                .floor()
                .clamp(0.0, f32::from(rendition.columns(cols) - 1)) as u16,
        )
    };
    let mouse_bytes = if remote_mouse {
        let protocol = mouse::Protocol {
            mode: mouse_mode,
            encoding: parser.screen().mouse_protocol_encoding(),
            report_wheel: !scroll_locally,
        };
        view.mouse.report(ui, &response, protocol, |pos| {
            coordinate(pos, parser.screen())
        })
    } else {
        view.mouse = Default::default();
        Vec::new()
    };
    if !mouse_bytes.is_empty()
        && let Err(error) = session.write_bytes(&mouse_bytes)
    {
        tab.error = Some(error.to_string());
    }
    if local_mouse
        && (response.double_clicked() || response.triple_clicked())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let point = coordinate(pos, parser.screen());
        view.selection = Some(if response.triple_clicked() {
            crate::tabs::terminal::Selection {
                anchor: (parser.screen().visible_row_id() + u64::from(point.0), 0),
                end: (
                    parser.screen().visible_row_id() + u64::from(point.0),
                    cols - 1,
                ),
            }
        } else {
            selection::word(parser.screen(), point)
        });
        selection::snapshot(parser.screen(), view);
    }
    if response.has_focus()
        && matches!(status, Status::Exited | Status::Failed(_))
        && ui.input(|i| i.key_pressed(egui::Key::Enter))
    {
        intent = Some(Intent::ReconnectTerminal);
    }
    if local_mouse
        && response.drag_started()
        && let Some(pos) = ui.input(|i| i.pointer.press_origin())
    {
        let anchor = selection::character(parser.screen(), coordinate(pos, parser.screen()));
        view.selection_snapshot = None;
        view.selection_anchor = Some(anchor.clone());
        view.selection = Some(anchor);
        view.paused_output = true;
    }
    if local_mouse
        && response.dragged()
        && let Some(pos) = response.interact_pointer_pos()
    {
        let now = ui.input(|i| i.time);
        if (pos.y < terminal.top() || pos.y > terminal.bottom())
            && !parser.screen().alternate_screen()
        {
            if now >= view.next_drag_scroll {
                let offset = parser.screen().scrollback();
                parser.set_scrollback(if pos.y < terminal.top() {
                    offset.saturating_add(1)
                } else {
                    offset.saturating_sub(1)
                });
                view.next_drag_scroll = now + 0.016;
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        let target = selection::character(parser.screen(), coordinate(pos, parser.screen()));
        if let Some(anchor) = &view.selection_anchor {
            view.selection = Some(if target.anchor >= anchor.anchor {
                crate::tabs::terminal::Selection {
                    anchor: anchor.anchor,
                    end: target.end,
                }
            } else {
                crate::tabs::terminal::Selection {
                    anchor: anchor.end,
                    end: target.anchor,
                }
            });
        }
    }
    if local_mouse && response.drag_stopped() {
        selection::snapshot(parser.screen(), view);
    }
    if !standalone {
        let now = ui.input(|input| input.time);
        if windows_local && status == Status::Ready {
            let screen = parser.screen();
            let (row, col) = screen.cursor_position();
            let position = (!screen.hide_cursor() && screen.scrollback() == 0)
                .then(|| (screen.visible_row_id() + u64::from(row), col));
            view.cursor.follow_console_output(now, position);
        }
        if response.has_focus()
            && ui.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key { pressed: true, .. }
                            | egui::Event::Text(_)
                            | egui::Event::Paste(_)
                            | egui::Event::Copy
                            | egui::Event::Cut
                            | egui::Event::Ime(_)
                    )
                })
            })
        {
            view.cursor.reset(now);
        }
        let (cursor_visible, next_edge) = if interactive && view.appearance().cursor_blink {
            view.cursor.sample(now, status == Status::Ready)
        } else {
            (true, None)
        };
        if !parser.screen().hide_cursor()
            && parser.screen().scrollback() == 0
            && ui.is_rect_visible(terminal)
            && ui.input(|input| input.viewport().minimized != Some(true))
            && let Some(delay) = next_edge
        {
            ui.ctx().request_repaint_after(delay);
        }
        paint::screen(
            ui,
            parser.screen(),
            terminal,
            &font,
            egui::vec2(cell_width, height),
            view,
            cursor_visible,
        );
    }
    let bar = egui::Rect::from_min_max(egui::pos2(bounds.left(), terminal.bottom()), bounds.max);
    if show_footer && !standalone {
        let footer = status_bar::Footer {
            connection,
            session,
            view,
            error: tab.error.as_deref(),
            status: &status,
            transfer: &transfer,
        };
        let ai_open = (show_tools && connection.kind() == "SSH").then_some(ai_open);
        if let Some(action) = footer.draw(ui, bar, icons, show_tools, ai_open) {
            intent = Some(action);
        }
    }
    let menu = local_mouse
        .then(|| {
            egui::Popup::context_menu(&response).show(|ui| {
                if view.key_actions.running() && ui.button("停止本地脚本").clicked() {
                    view.key_actions.cancel();
                    ui.close();
                }
                if session.logon_pending() && ui.button("停止自动登录").clicked() {
                    if let Err(error) = session.cancel_logon() {
                        tab.error = Some(error.to_string());
                    }
                    ui.close();
                }
                if ui
                    .add_enabled(view.has_selection(), egui::Button::new("复制"))
                    .clicked()
                {
                    ui.ctx().copy_text(selection::copy(parser.screen(), view));
                    ui.close();
                }
                if ui.button("粘贴").clicked() {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    ui.close();
                }
                if ui
                    .add_enabled(view.has_selection(), egui::Button::new("复制并粘贴"))
                    .clicked()
                {
                    let copied = selection::copy(parser.screen(), view);
                    ui.ctx().copy_text(copied.clone());
                    match input::prepare_paste(view, copied, parser.screen().bracketed_paste()) {
                        Ok(Some(pasted)) => {
                            if let Err(error) = session.write(&pasted) {
                                tab.error = Some(error.to_string());
                            } else {
                                parser.set_scrollback(0);
                                view.paused_output = false;
                            }
                        }
                        Ok(None) => {}
                        Err(error) => tab.error = Some(error.to_string()),
                    }
                    ui.close();
                }
                if connection.kind() == "LOCAL_TERMINAL" {
                    if ui.add(crate::compact_menu::Item::new("清屏")).clicked() {
                        // Match LocalTerminalPane: clear the emulated display, never run a shell command.
                        parser.process(b"\x1b[2J\x1b[H");
                        parser.set_scrollback(0);
                        view.clear_selection();
                        view.paused_output = false;
                        ui.ctx().request_repaint();
                        ui.close();
                    }
                    return ui.will_parent_close();
                }
                ui.separator();
                if ui.button("全选").clicked() {
                    view.paused_output = true;
                    view.selection = Some(crate::tabs::terminal::Selection {
                        anchor: (parser.screen().first_retained_row(), 0),
                        end: (
                            parser.screen().first_retained_row()
                                + parser.screen().history_len() as u64
                                + u64::from(rows)
                                - 1,
                            cols - 1,
                        ),
                    });
                    selection::snapshot(parser.screen(), view);
                    ui.close();
                }
                if ui
                    .add_enabled(view.has_selection(), egui::Button::new("清除选择"))
                    .clicked()
                {
                    view.clear_selection();
                    ui.close();
                }
                ui.will_parent_close()
            })
        })
        .flatten();
    if menu.is_some_and(|menu| menu.inner) && !standalone {
        // A click on a popup item can take focus away from the terminal.
        view.focused_once = false;
        input::focus_terminal(ui, &response, view, accepts_input, standalone);
        view.cursor.reset(ui.input(|input| input.time));
        ui.ctx().request_repaint();
    }
    if !standalone
        && response.has_focus()
        && status == Status::Ready
        && view.pending_paste.is_none()
    {
        if let Some((cursor, _, _)) = paint::cursor_cell(
            parser.screen(),
            terminal.min,
            egui::vec2(cell_width, height),
        ) {
            ui.output_mut(|output| {
                output.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Terminal,
                    rect: terminal,
                    cursor_rect: cursor,
                    should_interrupt_composition: false,
                })
            });
            if !view.composition.is_empty() {
                paint::composition(
                    &ui.painter().with_clip_rect(terminal),
                    cursor,
                    &view.composition,
                    &font,
                    view.appearance(),
                );
            }
        }
        let events = ui.input(|i| i.events.clone());
        let control_copy = input::has_control_key(&events, egui::Key::C);
        let control_paste = input::has_control_key(&events, egui::Key::V);
        let profile = view
            .ssh_options
            .as_ref()
            .map(|options| options.terminal_type);
        let mut events = events.into_iter().peekable();
        while let Some(event) = events.next() {
            if !input::accept_terminal_input(&mut view.composition, &event, events.peek()) {
                continue;
            }
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = &event
                && let Some(options) = view.ssh_options.as_deref()
                && let Some(mapping) = input::manual_mapping(Some(options), *key, *modifiers)
                && mapping.kind != tomato_core::ssh_terminal::keymap::Kind::Send
            {
                if !repeat {
                    let result = tomato_core::ssh_terminal::keymap::LocalAction::parse(
                        mapping.kind,
                        &mapping.sequence,
                    )
                    .and_then(|action| {
                        view.key_actions
                            .request(action, None, options.allow_local_key_actions)
                    });
                    if let Err(error) = result {
                        tab.error = Some(error.to_string());
                    }
                    ui.ctx().request_repaint();
                }
                continue;
            }
            if let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = &event
                && let Some(data) = input::mapped_key(view.ssh_options.as_deref(), *key, *modifiers)
            {
                send_input(ui.ctx(), session, parser, view, &mut tab.error, &data);
                continue;
            }
            if let egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = &event
                && let Some(action) = input::imported_action(
                    view.ssh_options.as_deref(),
                    *key,
                    *physical_key,
                    *modifiers,
                )
            {
                use tomato_core::ssh_terminal::{decode_sequence, keymap::Action};
                let data = match action {
                    Action::Send(sequence) => decode_sequence(sequence).ok(),
                    Action::TerminalKey(name) => egui::Key::from_name(name)
                        .and_then(|key| {
                            terminal_key(
                                key,
                                egui::Modifiers::NONE,
                                parser.screen().application_cursor(),
                            )
                        })
                        .map(String::into_bytes),
                    Action::Disable => None,
                    Action::Copy => {
                        ui.ctx().copy_text(selection::copy(parser.screen(), view));
                        None
                    }
                    Action::Paste => {
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                        None
                    }
                    Action::ClearScreen => {
                        parser.process(b"\x1b[2J\x1b[H");
                        parser.set_scrollback(0);
                        view.clear_selection();
                        view.paused_output = false;
                        None
                    }
                    Action::Scroll(lines) => {
                        let offset = parser
                            .screen()
                            .scrollback()
                            .saturating_add_signed(isize::from(*lines));
                        parser.set_scrollback(offset);
                        view.paused_output = parser.screen().scrollback() > 0;
                        None
                    }
                    Action::Local(action) => {
                        if !repeat && let Some(options) = &view.ssh_options {
                            let directory = options
                                .imported_keymap
                                .as_ref()
                                .and_then(|map| map.directory.clone());
                            if let Err(error) = view.key_actions.request(
                                action.clone(),
                                directory,
                                options.allow_local_key_actions,
                            ) {
                                tab.error = Some(error.to_string());
                            }
                            ui.ctx().request_repaint();
                        }
                        None
                    }
                };
                // Winit sends the text from a printable key immediately after its key event.
                if matches!(events.peek(), Some(egui::Event::Text(_))) {
                    events.next();
                }
                if let Some(data) = data {
                    send_input(ui.ctx(), session, parser, view, &mut tab.error, &data);
                }
                continue;
            }
            let data = match event {
                egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                    view.composition = text.chars().take(512).collect();
                    None
                }
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                    view.composition.clear();
                    Some(text)
                }
                egui::Event::Ime(egui::ImeEvent::DeleteSurrounding {
                    before_chars,
                    after_chars,
                }) => Some(format!(
                    "{}{}",
                    input::backspace_char(view.ssh_options.as_deref(), windows_local, false)
                        .to_string()
                        .repeat(before_chars.min(1024)),
                    "\u{1b}[3~".repeat(after_chars.min(1024))
                )),
                egui::Event::Copy if control_copy => None,
                egui::Event::Copy => {
                    ui.ctx().copy_text(selection::copy(parser.screen(), view));
                    None
                }
                egui::Event::Cut => Some("\u{18}".into()),
                egui::Event::Paste(_) if control_paste => None,
                egui::Event::Paste(text) => {
                    // RequestPaste delivers text on a later frame. The held modifiers may differ.
                    match input::prepare_paste(view, text, parser.screen().bracketed_paste()) {
                        Ok(text) => text,
                        Err(error) => {
                            tab.error = Some(error.to_string());
                            None
                        }
                    }
                }
                egui::Event::Text(text) => Some(text),
                egui::Event::Key {
                    key: egui::Key::V,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.shift && modifiers.ctrl => {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    None
                }
                egui::Event::Key {
                    key: egui::Key::C,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.shift && modifiers.ctrl => {
                    ui.ctx().copy_text(selection::copy(parser.screen(), view));
                    None
                }
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    repeat: true,
                    ..
                } if windows_local => {
                    // A held Enter would submit repeatedly as soon as the local shell returns.
                    None
                }
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    modifiers,
                    ..
                } => Some(
                    input::backspace_char(
                        view.ssh_options.as_deref(),
                        windows_local,
                        modifiers.ctrl,
                    )
                    .to_string(),
                ),
                egui::Event::Key {
                    key: egui::Key::Tab,
                    pressed: true,
                    modifiers,
                    ..
                } if connection.kind() == "TN3270" && modifiers.shift => Some("\x1b[Z".into()),
                egui::Event::Key {
                    pressed: true,
                    modifiers,
                    ..
                } if !cfg!(target_os = "macos")
                    && input::is_xterm(profile)
                    && modifiers.alt
                    && !modifiers.ctrl
                    && !modifiers.mac_cmd
                    && matches!(events.peek(), Some(egui::Event::Text(_))) =>
                {
                    match events.next() {
                        Some(egui::Event::Text(text)) => Some(format!("\x1b{text}")),
                        _ => None,
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => input::profile_key(
                    key,
                    modifiers,
                    parser.screen().application_cursor(),
                    profile,
                ),
                _ => None,
            };
            if let Some(data) = data {
                send_input(
                    ui.ctx(),
                    session,
                    parser,
                    view,
                    &mut tab.error,
                    data.as_bytes(),
                );
            }
            if view.pending_paste.is_some() {
                break;
            }
        }
    }
    if status == Status::Ready {
        if interactive
            && let Some(text) = input::paste_dialog(ui.ctx(), &tab.id, &mut view.pending_paste)
        {
            let data = input::paste(text, parser.screen().bracketed_paste());
            view.clear_selection();
            send_input(
                ui.ctx(),
                session,
                parser,
                view,
                &mut tab.error,
                data.as_bytes(),
            );
        }
    } else {
        view.pending_paste = None;
    }
    if interactive && let Status::Authentication { title, prompts } = status {
        view.focused_once = false;
        let first_prompt = view.answers.is_empty();
        view.answers.resize(prompts.len(), String::new());
        crate::native_dialog::Window::new(title)
            .id(egui::Id::new(("ssh-auth", &tab.id)))
            .collapsible(false)
            .resizable(false)
            .show(ui.ctx(), |ui| {
                let mut enter = false;
                for (index, prompt) in prompts.iter().enumerate() {
                    ui.label(&prompt.label);
                    let response = ui
                        .add(TextEdit::singleline(&mut view.answers[index]).password(!prompt.echo));
                    if index == 0 && first_prompt {
                        response.request_focus();
                    }
                    enter |= (response.has_focus() || response.lost_focus())
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                }
                ui.horizontal(|ui| {
                    if (ui.button("确定").clicked() || enter)
                        && let Err(error) = session.answer(std::mem::take(&mut view.answers))
                    {
                        tab.error = Some(error.to_string());
                    }
                    if ui.button("取消").clicked() {
                        intent = Some(Intent::Close);
                    }
                });
            });
    }
    intent
}

fn send_input(
    ctx: &egui::Context,
    session: &tomato_services::terminal::Terminal,
    parser: &mut vt100::Parser,
    view: &mut crate::tabs::terminal::TerminalViewState,
    error: &mut Option<String>,
    data: &[u8],
) {
    let mut rz = false;
    if let Ok(text) = std::str::from_utf8(data) {
        for c in text.chars() {
            match c {
                '\r' | '\n' => {
                    let line = view.input_line.trim();
                    rz |= line == "rz" || line.starts_with("rz ");
                    view.input_line.clear();
                }
                '\u{3}' | '\u{15}' => view.input_line.clear(),
                '\u{7f}' | '\u{8}' => {
                    view.input_line.pop();
                }
                c if !c.is_control() && view.input_line.len() < 4096 => view.input_line.push(c),
                _ => {}
            }
        }
    }
    if let Err(cause) = session.write_bytes(data) {
        *error = Some(cause.to_string());
    } else {
        if view
            .ssh_options
            .as_ref()
            .is_some_and(|options| !options.terminal_type.legacy())
        {
            parser.set_shell_interrupt_pending(
                data == b"\x03" && session.transfer_state().upload().is_none(),
            );
        }
        if rz
            && view.ssh.is_some()
            && let Err(cause) = session.prepare_upload()
        {
            *error = Some(cause.to_string());
        }
    }
    parser.set_scrollback(0);
    view.paused_output = false;
    ctx.request_repaint();
}

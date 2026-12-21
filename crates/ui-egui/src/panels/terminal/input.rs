pub(super) fn paste(text: String, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        format!("\x1b[200~{text}\x1b[201~")
    } else {
        text
    }
}

pub(super) fn prepare_paste(
    view: &mut crate::tabs::terminal::TerminalViewState,
    text: String,
    bracketed: bool,
) -> anyhow::Result<Option<String>> {
    let confirm = text.contains(['\r', '\n'])
        && view
            .ssh_options
            .as_ref()
            .is_some_and(|options| options.confirm_multiline_paste);
    anyhow::ensure!(
        text.len() <= 1024 * 1024,
        "单次终端输入最多 1 MiB，请分批粘贴"
    );
    view.clear_selection();
    if confirm {
        view.pending_paste = Some(text);
        Ok(None)
    } else {
        Ok(Some(paste(text, bracketed)))
    }
}

pub(super) fn paste_dialog(
    ctx: &egui::Context,
    tab: &str,
    pending: &mut Option<String>,
) -> Option<String> {
    let text = pending.as_mut()?;
    let (mut paste, mut cancel) = (false, false);
    let dialog = crate::native_dialog::placement::center_modal(
        ctx,
        egui::Id::new(("ssh-paste-confirm", tab)),
        "确认粘贴到 SSH 终端",
    )
    .width(440.)
    .show(ctx, |ui| {
        ui.heading("确认粘贴到 SSH 终端");
        egui::ScrollArea::vertical()
            .max_height(180.)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(text)
                        .code_editor()
                        .char_limit(1024 * 1024)
                        .desired_width(420.),
                );
            });
        ui.horizontal(|ui| {
            paste |= ui.button("粘贴").clicked();
            cancel |= ui.button("取消").clicked();
        });
    });
    if paste {
        pending.take()
    } else {
        if cancel || dialog.should_close() {
            pending.take();
        }
        None
    }
}

pub(super) fn mapped_key(
    options: Option<&tomato_core::ssh_terminal::Options>,
    key: egui::Key,
    modifiers: egui::Modifiers,
) -> Option<Vec<u8>> {
    let mapping = manual_mapping(options, key, modifiers)?;
    if mapping.kind != tomato_core::ssh_terminal::keymap::Kind::Send {
        return None;
    }
    tomato_core::ssh_terminal::decode_sequence(&mapping.sequence).ok()
}

pub(super) fn manual_mapping(
    options: Option<&tomato_core::ssh_terminal::Options>,
    key: egui::Key,
    modifiers: egui::Modifiers,
) -> Option<&tomato_core::ssh_terminal::KeyMapping> {
    if modifiers.mac_cmd {
        return None;
    }
    options?.key_mappings.iter().find(|mapping| {
        mapping.key == key.name()
            && mapping.ctrl == modifiers.ctrl
            && mapping.alt == modifiers.alt
            && mapping.shift == modifiers.shift
    })
}

pub(super) fn imported_action(
    options: Option<&tomato_core::ssh_terminal::Options>,
    key: egui::Key,
    physical: Option<egui::Key>,
    modifiers: egui::Modifiers,
) -> Option<&tomato_core::ssh_terminal::keymap::Action> {
    if modifiers.mac_cmd {
        return None;
    }
    let bindings = &options?.imported_keymap.as_ref()?.bindings;
    let find = |key: egui::Key| {
        bindings
            .iter()
            .find(|binding| {
                binding.key == key.name()
                    && binding.ctrl == modifiers.ctrl
                    && binding.alt == modifiers.alt
                    && binding.shift == modifiers.shift
            })
            .map(|binding| &binding.action)
    };
    find(key).or_else(|| physical.and_then(find))
}

pub(super) fn backspace_char(
    ssh_options: Option<&tomato_core::ssh_terminal::Options>,
    windows_local: bool,
    ctrl: bool,
) -> char {
    if let Some(options) = ssh_options {
        return char::from(options.backspace.byte());
    }
    // ConPTY can interpret BS as Ctrl+Backspace. DEL is its plain Backspace.
    if windows_local && !ctrl {
        '\x7f'
    } else {
        '\x08'
    }
}

pub(super) fn profile_key(
    key: egui::Key,
    modifiers: egui::Modifiers,
    application: bool,
    profile: Option<tomato_core::ssh_terminal::TerminalType>,
) -> Option<String> {
    use egui::Key;
    use tomato_core::ssh_terminal::TerminalType;
    if let Some(profile) = profile.filter(|profile| profile.legacy()) {
        let key_sequence = match key {
            Key::ArrowUp => Some("\x0b"),
            Key::ArrowDown if profile == TerminalType::Tvi925 => Some("\x16"),
            Key::ArrowDown => Some("\n"),
            Key::ArrowLeft => Some("\x08"),
            Key::ArrowRight => Some("\x0c"),
            Key::Home => Some("\x1e"),
            Key::Insert => Some("\x1bQ"),
            Key::Delete => Some("\x1bW"),
            Key::PageUp => Some("\x1bJ"),
            Key::PageDown => Some("\x1bK"),
            Key::Tab if modifiers.shift => Some("\x1bI"),
            _ => None,
        };
        if let Some(sequence) = key_sequence {
            return Some(sequence.into());
        }
        if let Some(number) = key
            .name()
            .strip_prefix('F')
            .and_then(|value| value.parse::<u8>().ok())
            && (1..=16).contains(&number)
        {
            let first = if modifiers.shift { b'`' } else { b'@' };
            return Some(format!("\x01{}\r", char::from(first + number - 1)));
        }
    }
    if profile == Some(TerminalType::Linux) {
        let suffix = match key {
            Key::F1 => Some('A'),
            Key::F2 => Some('B'),
            Key::F3 => Some('C'),
            Key::F4 => Some('D'),
            Key::F5 => Some('E'),
            _ => None,
        };
        if let Some(suffix) = suffix {
            return Some(format!("\x1b[[{suffix}"));
        }
    }
    if profile == Some(TerminalType::ScoAnsi)
        && !modifiers.alt
        && let Some(number) = key
            .name()
            .strip_prefix('F')
            .and_then(|value| value.parse::<u8>().ok())
        && (1..=12).contains(&number)
    {
        let first = match (modifiers.ctrl, modifiers.shift) {
            (false, false) => b'M',
            (false, true) => b'Y',
            (true, false) => b'k',
            (true, true) => b'w',
        };
        return Some(format!("\x1b[{}", char::from(first + number - 1)));
    }
    if is_xterm(profile)
        && let Some(sequence) = xterm_modified_key(key, modifiers)
    {
        return Some(sequence);
    }
    terminal_key(key, modifiers, application)
}

pub(super) fn is_xterm(profile: Option<tomato_core::ssh_terminal::TerminalType>) -> bool {
    use tomato_core::ssh_terminal::TerminalType;
    matches!(profile, Some(TerminalType::Xterm | TerminalType::Xterm256))
}

fn xterm_modified_key(key: egui::Key, modifiers: egui::Modifiers) -> Option<String> {
    use egui::Key;
    let parameter =
        1 + u8::from(modifiers.shift) + 2 * u8::from(modifiers.alt) + 4 * u8::from(modifiers.ctrl);
    if parameter == 1 || modifiers.mac_cmd {
        return None;
    }
    if key == Key::Tab && parameter == 2 {
        return Some("\x1b[Z".into());
    }
    let (number, suffix) = match key {
        Key::ArrowUp => (1, 'A'),
        Key::ArrowDown => (1, 'B'),
        Key::ArrowRight => (1, 'C'),
        Key::ArrowLeft => (1, 'D'),
        Key::Home => (1, 'H'),
        Key::End => (1, 'F'),
        Key::F1 => (1, 'P'),
        Key::F2 => (1, 'Q'),
        Key::F3 => (1, 'R'),
        Key::F4 => (1, 'S'),
        Key::Insert => (2, '~'),
        Key::Delete => (3, '~'),
        Key::PageUp => (5, '~'),
        Key::PageDown => (6, '~'),
        Key::F5 => (15, '~'),
        Key::F6 => (17, '~'),
        Key::F7 => (18, '~'),
        Key::F8 => (19, '~'),
        Key::F9 => (20, '~'),
        Key::F10 => (21, '~'),
        Key::F11 => (23, '~'),
        Key::F12 => (24, '~'),
        _ => return None,
    };
    Some(format!("\x1b[{number};{parameter}{suffix}"))
}

pub(super) fn accept_terminal_input(
    composition: &mut String,
    event: &egui::Event,
    next: Option<&egui::Event>,
) -> bool {
    use egui::{Event, ImeEvent};
    match event {
        Event::Key { pressed: true, .. } if !composition.is_empty() => {
            if matches!(
                next,
                Some(Event::Ime(ImeEvent::Preedit { .. } | ImeEvent::Commit(_)))
            ) {
                return false;
            }
            // The platform filters IME-owned key presses. A regular key must not
            // be lost if the input method left an old preedit on the terminal.
            composition.clear();
        }
        Event::Text(_) | Event::Paste(_) | Event::WindowFocused(false) => composition.clear(),
        _ => {}
    }
    true
}

pub(super) fn has_control_key(events: &[egui::Event], key: egui::Key) -> bool {
    events.iter().any(|event| matches!(event, egui::Event::Key {
        key: pressed_key, pressed: true, modifiers, ..
    } if *pressed_key == key && modifiers.ctrl && !modifiers.shift && !modifiers.alt && !modifiers.mac_cmd))
}
pub(super) fn retain_focus(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
    }
}
pub(super) fn focus_terminal(
    ui: &egui::Ui,
    response: &egui::Response,
    view: &mut crate::tabs::terminal::TerminalViewState,
    accepts_input: bool,
    standalone: bool,
) {
    let modal = ui.memory(|memory| {
        memory
            .top_modal_layer()
            .is_some_and(|layer| layer != response.layer_id)
    });
    if !ui.is_enabled() || !response.enabled() || modal {
        if ui.memory(|memory| memory.has_focus(response.id)) {
            response.surrender_focus();
        }
        view.focused_once = false;
        return;
    }
    if accepts_input && !standalone && !view.focused_once {
        if !ui.memory(|m| m.has_focus(response.id)) {
            response.request_focus();
            view.cursor.reset(ui.input(|input| input.time));
        }
        // egui only installs a focus lock after a widget held focus in the
        // preceding frame. Keep activation pending until that lock can stick.
        view.focused_once =
            response.has_focus() && ui.memory(|m| m.had_focus_last_frame(response.id));
        if !view.focused_once && ui.input(|i| i.focused) {
            ui.ctx().request_repaint();
        }
    }
    retain_focus(ui, response);
}

pub(super) fn terminal_key(
    key: egui::Key,
    modifiers: egui::Modifiers,
    application: bool,
) -> Option<String> {
    use egui::Key;
    if modifiers.ctrl && !modifiers.alt {
        let letters = [
            Key::A,
            Key::B,
            Key::C,
            Key::D,
            Key::E,
            Key::F,
            Key::G,
            Key::H,
            Key::I,
            Key::J,
            Key::K,
            Key::L,
            Key::M,
            Key::N,
            Key::O,
            Key::P,
            Key::Q,
            Key::R,
            Key::S,
            Key::T,
            Key::U,
            Key::V,
            Key::W,
            Key::X,
            Key::Y,
            Key::Z,
        ];
        if let Some(index) = letters.iter().position(|value| *value == key) {
            return Some(char::from(index as u8 + 1).to_string());
        }
        match key {
            Key::Space => return Some("\0".into()),
            Key::OpenBracket => return Some("\u{1b}".into()),
            Key::Backslash => return Some("\u{1c}".into()),
            Key::CloseBracket => return Some("\u{1d}".into()),
            Key::Num6 if modifiers.shift => return Some("\u{1e}".into()),
            Key::Minus if modifiers.shift => return Some("\u{1f}".into()),
            Key::Questionmark => return Some("\u{7f}".into()),
            _ => {}
        }
    }
    if matches!(
        key,
        Key::ArrowUp | Key::ArrowDown | Key::ArrowRight | Key::ArrowLeft | Key::Home | Key::End
    ) {
        let code = match key {
            Key::ArrowUp => 'A',
            Key::ArrowDown => 'B',
            Key::ArrowRight => 'C',
            Key::ArrowLeft => 'D',
            Key::Home => 'H',
            _ => 'F',
        };
        // TerminalView dispatches special keys before its Control shortcuts.
        return Some(format!(
            "\u{1b}{}{code}",
            if application { "O" } else { "[" }
        ));
    }
    Some(
        match key {
            Key::Enter => "\r",
            Key::Backspace => "\u{8}",
            Key::Tab => "\t",
            Key::Escape => "\u{1b}",
            Key::ArrowUp => "\u{1b}[A",
            Key::ArrowDown => "\u{1b}[B",
            Key::ArrowRight => "\u{1b}[C",
            Key::ArrowLeft => "\u{1b}[D",
            Key::Home => "\u{1b}[H",
            Key::End => "\u{1b}[F",
            Key::Delete => "\u{1b}[3~",
            Key::PageUp => "\u{1b}[5~",
            Key::PageDown => "\u{1b}[6~",
            Key::Insert => "\u{1b}[2~",
            Key::F1 => "\u{1b}OP",
            Key::F2 => "\u{1b}OQ",
            Key::F3 => "\u{1b}OR",
            Key::F4 => "\u{1b}OS",
            Key::F5 => "\u{1b}[15~",
            Key::F6 => "\u{1b}[17~",
            Key::F7 => "\u{1b}[18~",
            Key::F8 => "\u{1b}[19~",
            Key::F9 => "\u{1b}[20~",
            Key::F10 => "\u{1b}[21~",
            Key::F11 => "\u{1b}[23~",
            Key::F12 => "\u{1b}[24~",
            _ => return None,
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_preedit_never_blocks_search_navigation_or_normal_editing_keys() {
        use egui::{Event, ImeEvent, Key, Modifiers};
        let press = |key| Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut composition = String::from("候选");
        let commit = Event::Ime(ImeEvent::Commit("内容".into()));
        assert!(!accept_terminal_input(
            &mut composition,
            &press(Key::Enter),
            Some(&commit)
        ));
        assert_eq!(composition, "候选");

        for key in [
            Key::Enter,
            Key::Escape,
            Key::N,
            Key::I,
            Key::Tab,
            Key::ArrowDown,
            Key::Home,
            Key::Delete,
        ] {
            composition.push_str("残留候选");
            assert!(accept_terminal_input(&mut composition, &press(key), None));
            assert!(composition.is_empty());
        }
    }

    #[test]
    fn xterm_editor_keys_keep_normal_application_and_modified_sequences_distinct() {
        use egui::{Key, Modifiers};
        use tomato_core::ssh_terminal::TerminalType;
        let profile = Some(TerminalType::Xterm256);
        for (key, modifiers, application, expected) in [
            (Key::Enter, Modifiers::NONE, true, "\r"),
            (Key::Escape, Modifiers::NONE, true, "\x1b"),
            (Key::OpenBracket, Modifiers::CTRL, true, "\x1b"),
            (Key::Tab, Modifiers::NONE, false, "\t"),
            (Key::Tab, Modifiers::SHIFT, true, "\x1b[Z"),
            (Key::ArrowDown, Modifiers::NONE, false, "\x1b[B"),
            (Key::ArrowDown, Modifiers::NONE, true, "\x1bOB"),
            (Key::ArrowLeft, Modifiers::CTRL, true, "\x1b[1;5D"),
            (Key::Home, Modifiers::ALT, false, "\x1b[1;3H"),
            (Key::End, Modifiers::NONE, true, "\x1bOF"),
            (Key::PageUp, Modifiers::SHIFT, true, "\x1b[5;2~"),
            (Key::PageDown, Modifiers::NONE, false, "\x1b[6~"),
            (Key::Insert, Modifiers::NONE, false, "\x1b[2~"),
            (Key::Delete, Modifiers::NONE, false, "\x1b[3~"),
            (Key::F2, Modifiers::NONE, true, "\x1bOQ"),
            (Key::F5, Modifiers::SHIFT, true, "\x1b[15;2~"),
            (Key::F12, Modifiers::NONE, true, "\x1b[24~"),
            (Key::C, Modifiers::CTRL, false, "\x03"),
            (Key::V, Modifiers::CTRL, false, "\x16"),
        ] {
            assert_eq!(
                profile_key(key, modifiers, application, profile).as_deref(),
                Some(expected),
                "{key:?}"
            );
        }
        assert_eq!(profile_key(Key::N, Modifiers::NONE, true, profile), None);
        assert_eq!(profile_key(Key::I, Modifiers::NONE, true, profile), None);
        assert_eq!(
            profile_key(
                Key::Tab,
                Modifiers::SHIFT,
                false,
                Some(TerminalType::Tvi925)
            )
            .as_deref(),
            Some("\x1bI")
        );
    }

    #[test]
    fn ssh_key_mapping_respects_modifiers_and_multiline_paste_stays_pending() {
        use tomato_core::ssh_terminal::{KeyMapping, Options};
        let mut view = crate::tabs::terminal::TerminalViewState {
            ssh_options: Some(Box::new(Options {
                confirm_multiline_paste: true,
                key_mappings: vec![KeyMapping {
                    key: egui::Key::F5.name().into(),
                    ctrl: true,
                    alt: false,
                    shift: false,
                    sequence: r"\e[99~".into(),
                    kind: tomato_core::ssh_terminal::keymap::Kind::Send,
                }],
                ..Default::default()
            })),
            ..Default::default()
        };
        let options = view.ssh_options.as_deref();
        assert_eq!(
            mapped_key(options, egui::Key::F5, egui::Modifiers::CTRL),
            Some(b"\x1b[99~".to_vec())
        );
        assert_eq!(
            mapped_key(options, egui::Key::F5, egui::Modifiers::NONE),
            None
        );
        view.selection_snapshot = Some("abc\ndef".into());
        assert_eq!(
            prepare_paste(&mut view, "abc\ndef".into(), true).unwrap(),
            None
        );
        assert_eq!(view.pending_paste.as_deref(), Some("abc\ndef"));
        assert!(!view.has_selection());
        view.selection_snapshot = Some("abc".into());
        assert_eq!(
            prepare_paste(&mut view, "abc".into(), true)
                .unwrap()
                .as_deref(),
            Some("\x1b[200~abc\x1b[201~")
        );
        assert!(!view.has_selection());
    }
    #[test]
    fn modal_password_keeps_input_while_the_background_terminal_is_ready() {
        let context = egui::Context::default();
        let id = egui::Id::new("background-terminal");
        let mut view = crate::tabs::terminal::TerminalViewState::default();
        let mut password = String::new();
        let mut leaked = String::new();
        for phase in 0..6 {
            let mut out = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    focused: true,
                    events: if phase == 2 {
                        vec![egui::Event::Text("fixture-only".into())]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
                |ui| {
                    let mut background =
                        ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    if phase == 1 || phase == 2 {
                        background.disable();
                    }
                    let response = background.interact(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 500.)),
                        id,
                        egui::Sense::click(),
                    );
                    focus_terminal(&background, &response, &mut view, true, false);
                    if phase == 2 && response.has_focus() {
                        for event in ui.input(|i| i.events.clone()) {
                            if let egui::Event::Text(text) = event {
                                leaked.push_str(&text);
                            }
                        }
                    }
                    if phase == 1 || phase == 2 {
                        egui::Modal::new(egui::Id::new("password-modal")).show(ui.ctx(), |ui| {
                            let field =
                                ui.add(egui::TextEdit::singleline(&mut password).password(true));
                            if phase == 1 {
                                field.request_focus();
                            }
                        });
                    }
                },
            );
            out.textures_delta.clear();
        }
        assert_eq!(password, "fixture-only");
        assert!(leaked.is_empty());
        assert!(context.memory(|m| m.has_focus(id)));
    }
    #[test]
    fn returning_to_terminal_tabs_recovers_focus_and_tab_while_standalone_files_keep_their_field() {
        let context = egui::Context::default();
        let mut views = [
            crate::tabs::terminal::TerminalViewState::default(),
            crate::tabs::terminal::TerminalViewState::default(),
        ];
        let ids = [
            egui::Id::new("first-terminal"),
            egui::Id::new("second-terminal"),
        ];
        let path_id = egui::Id::new("sftp-path");
        let mut path = String::new();
        let mut sent = String::new();
        for (step, active) in [Some(0), Some(1), Some(0), Some(0), None]
            .into_iter()
            .enumerate()
        {
            for (index, view) in views.iter_mut().enumerate() {
                if active != Some(index) {
                    view.deactivate();
                }
            }
            let events = if step == 3 {
                vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]
            } else {
                Vec::new()
            };
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    if let Some(index) = active {
                        let response = ui.interact(
                            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700., 500.)),
                            ids[index],
                            egui::Sense::click(),
                        );
                        focus_terminal(ui, &response, &mut views[index], true, false);
                        assert!(
                            response.has_focus(),
                            "activation step {step}, focused={:?}",
                            context.memory(|m| m.focused())
                        );
                        if ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                            sent.push_str(
                                &terminal_key(egui::Key::Tab, egui::Modifiers::NONE, false)
                                    .unwrap(),
                            );
                        }
                    } else {
                        let field = ui.add(egui::TextEdit::singleline(&mut path).id(path_id));
                        field.request_focus();
                        let response = ui.interact(
                            egui::Rect::from_min_size(egui::pos2(700., 0.), egui::vec2(0., 500.)),
                            egui::Id::new("standalone-files-terminal"),
                            egui::Sense::click(),
                        );
                        focus_terminal(ui, &response, &mut views[0], true, true);
                        assert!(field.has_focus());
                    }
                },
            );
            output.textures_delta.clear();
            if step == 0 {
                views[0].composition = "未完成的输入".into();
            }
            if step == 1 {
                assert!(views[0].composition.is_empty());
            }
            assert_eq!(
                context.memory(|m| m.focused()),
                Some(active.map_or(path_id, |index| ids[index]))
            );
        }
        assert_eq!(sent, "\t");
    }
    #[test]
    fn tab_stays_in_the_terminal_instead_of_focusing_the_next_control() {
        let context = egui::Context::default();
        let id = egui::Id::new("terminal-keyboard");
        for frame in 0..3 {
            let mut input = egui::RawInput {
                time: Some(f64::from(frame)),
                ..Default::default()
            };
            if frame == 2 {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
            let mut output = context.run_ui(input, |ui| {
                let response = ui.interact(
                    egui::Rect::from_min_size(egui::pos2(0., 0.), egui::vec2(300., 200.)),
                    id,
                    egui::Sense::click_and_drag(),
                );
                if frame == 0 {
                    response.request_focus();
                }
                retain_focus(ui, &response);
                let _ = ui.button("下一个控件");
                if frame == 2 {
                    assert!(ui.input(|input| input.key_pressed(egui::Key::Tab)));
                    assert!(response.has_focus());
                }
            });
            output.textures_delta.clear();
        }
        assert!(context.memory(|memory| memory.has_focus(id)));
    }
    #[test]
    fn unshifted_clipboard_keys_still_send_terminal_control_codes() {
        assert_eq!(
            terminal_key(egui::Key::C, egui::Modifiers::CTRL, false).as_deref(),
            Some("\x03")
        );
        assert_eq!(
            terminal_key(egui::Key::V, egui::Modifiers::CTRL, false).as_deref(),
            Some("\x16")
        );
    }
    #[test]
    fn terminal_keys_respect_application_mode_and_control_sequences() {
        assert_eq!(
            terminal_key(egui::Key::Tab, Default::default(), false).as_deref(),
            Some("\t")
        );
        assert_eq!(
            terminal_key(egui::Key::Tab, egui::Modifiers::SHIFT, false).as_deref(),
            Some("\t")
        );
        assert_eq!(
            terminal_key(egui::Key::Backspace, Default::default(), false).as_deref(),
            Some("\x08")
        );
        assert_eq!(
            terminal_key(egui::Key::ArrowUp, Default::default(), false).as_deref(),
            Some("\x1b[A")
        );
        assert_eq!(
            terminal_key(egui::Key::ArrowUp, Default::default(), true).as_deref(),
            Some("\x1bOA")
        );
        assert_eq!(
            terminal_key(
                egui::Key::R,
                egui::Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
                false
            )
            .as_deref(),
            Some("\x12")
        );
        assert_eq!(
            terminal_key(egui::Key::F12, Default::default(), false).as_deref(),
            Some("\x1b[24~")
        );
    }
    #[test]
    fn modified_special_keys_follow_original_dispatch_order() {
        for modifiers in [
            egui::Modifiers::CTRL,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
            egui::Modifiers::ALT,
            egui::Modifiers::CTRL | egui::Modifiers::ALT,
        ] {
            for (key, expected) in [
                (egui::Key::Tab, "\t"),
                (egui::Key::Backspace, "\x08"),
                (egui::Key::Enter, "\r"),
                (egui::Key::Escape, "\x1b"),
                (egui::Key::Delete, "\x1b[3~"),
                (egui::Key::ArrowLeft, "\x1b[D"),
                (egui::Key::Home, "\x1b[H"),
            ] {
                assert_eq!(
                    terminal_key(key, modifiers, false).as_deref(),
                    Some(expected)
                );
            }
            assert_eq!(
                terminal_key(egui::Key::ArrowUp, modifiers, true).as_deref(),
                Some("\x1bOA")
            );
        }
    }
    #[test]
    fn paste_normalizes_line_endings_and_preserves_bracketed_mode() {
        assert_eq!(paste("a\r\nb\nc\r".into(), false), "a\rb\rc\r");
        assert_eq!(paste("a\r\nb\n".into(), true), "\x1b[200~a\rb\r\x1b[201~");
    }
    #[test]
    fn clipboard_control_shortcuts_use_event_time_modifiers() {
        let events = [
            egui::Event::Key {
                key: egui::Key::V,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            },
            egui::Event::Paste("clipboard".into()),
            egui::Event::Key {
                key: egui::Key::V,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Default::default(),
            },
        ];
        assert!(has_control_key(&events, egui::Key::V));
        assert!(!has_control_key(&events, egui::Key::C));
        assert!(!has_control_key(&events[1..], egui::Key::V));
        // The extra raw key must not interfere with normal editor clipboard input.
        let context = egui::Context::default();
        let id = egui::Id::new("ordinary-editor-clipboard");
        let mut text = String::new();
        let mut output = context.run_ui(Default::default(), |ui| {
            egui::TextEdit::singleline(&mut text)
                .id(id)
                .show(ui)
                .response
                .request_focus();
        });
        output.textures_delta.clear();
        let mut output = context.run_ui(
            egui::RawInput {
                events: events.to_vec(),
                ..Default::default()
            },
            |ui| {
                egui::TextEdit::singleline(&mut text).id(id).show(ui);
            },
        );
        output.textures_delta.clear();
        assert_eq!(text, "clipboard");
    }
}

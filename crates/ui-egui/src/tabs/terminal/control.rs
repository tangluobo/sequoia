//! Small VT control side channel: display parsing remains owned by vt100.
use tomato_core::ssh_terminal::TerminalType;
mod legacy;

#[derive(Default)]
pub struct Control {
    sequence: Vec<u8>,
    osc: bool,
    profile: Option<TerminalType>,
    utf8_tail: u8,
    legacy: Option<legacy::Decoder>,
}
#[derive(Default)]
pub struct Actions {
    pub replies: Vec<String>,
    pub directory: Option<String>,
}
impl Control {
    pub fn configure(&mut self, profile: TerminalType) {
        if self.profile != Some(profile) {
            self.legacy = profile.legacy().then(|| legacy::Decoder::new(profile));
        }
        self.profile = Some(profile);
    }

    pub fn process(&mut self, bytes: &[u8], parser: &mut vt100::Parser) -> Actions {
        let mut actions = Actions::default();
        if let Some(decoder) = &mut self.legacy {
            for &byte in bytes {
                decoder.feed(byte, parser, &mut actions.replies);
            }
            return actions;
        }
        for &byte in bytes {
            let raw = [byte];
            let expanded = [27, byte.wrapping_sub(0x40)];
            let input = if self.profile.is_some() && self.is_c1(byte) {
                &expanded[..]
            } else {
                &raw[..]
            };
            for &byte in input {
                self.advance(byte, parser, &mut actions);
            }
        }
        actions
    }

    fn is_c1(&mut self, byte: u8) -> bool {
        if self.utf8_tail > 0 && (0x80..=0xbf).contains(&byte) {
            self.utf8_tail -= 1;
            return false;
        }
        self.utf8_tail = match byte {
            0xc2..=0xdf => 1,
            0xe0..=0xef => 2,
            0xf0..=0xf4 => 3,
            _ => 0,
        };
        matches!(byte, 0x84 | 0x85 | 0x88 | 0x8d..=0x90 | 0x98 | 0x9b..=0x9f)
    }

    fn advance(&mut self, byte: u8, parser: &mut vt100::Parser, actions: &mut Actions) {
        parser.process(&[byte]);
        if self.sequence.is_empty() {
            if byte == 27 {
                self.sequence.push(byte);
            }
            return;
        }
        self.sequence.push(byte);
        if self.sequence.len() > 4096 {
            self.sequence.clear();
            self.osc = false;
            return;
        }
        if self.sequence.len() == 2 {
            match byte {
                b']' => self.osc = true,
                b'[' => {}
                b'Z' => {
                    actions.replies.push(primary(self.profile).into());
                    self.sequence.clear();
                }
                _ => self.sequence.clear(),
            };
            return;
        }
        if self.osc {
            if byte == 7 || self.sequence.ends_with(b"\x1b\\") {
                let end = self.sequence.len() - if byte == 7 { 1 } else { 2 };
                if let Some(path) = directory(&self.sequence[2..end]) {
                    actions.directory = Some(path);
                }
                self.sequence.clear();
                self.osc = false;
            }
        } else if (0x40..=0x7e).contains(&byte) {
            let reply = match self.sequence.as_slice() {
                b"\x1b[c" | b"\x1b[0c" => Some(primary(self.profile).into()),
                b"\x1b[>c" | b"\x1b[>0c" => secondary(self.profile).map(str::to_owned),
                b"\x1b[5n" => Some("\x1b[0n".into()),
                b"\x1b[6n" | b"\x1b[?6n" => {
                    let (row, col) = parser.screen().reported_cursor_position();
                    Some(format!(
                        "\x1b[{}{};{}R",
                        if self.sequence[2] == b'?' { "?" } else { "" },
                        row + 1,
                        col + 1
                    ))
                }
                _ if self.profile.is_some() && self.sequence.ends_with(b"$p") => {
                    report_mode(&self.sequence, parser.screen())
                }
                _ => None,
            };
            if let Some(reply) = reply {
                actions.replies.push(reply);
            }
            self.sequence.clear();
        }
    }
}

fn primary(profile: Option<TerminalType>) -> &'static str {
    match profile {
        Some(TerminalType::Vt100) => "\x1b[?1;2c",
        Some(TerminalType::Vt102) => "\x1b[?6c",
        Some(TerminalType::Vt220) => "\x1b[?62;22c",
        Some(TerminalType::Vt320) => "\x1b[?63;22c",
        Some(TerminalType::Linux) => "\x1b[?6c",
        Some(TerminalType::Ansi | TerminalType::ScoAnsi) => "\x1b[?1;0c",
        Some(TerminalType::Xterm | TerminalType::Xterm256) => "\x1b[?62;4;22c",
        Some(
            TerminalType::Wyse50
            | TerminalType::Wyse60
            | TerminalType::Tvi910
            | TerminalType::Tvi925,
        ) => "",
        None => "\x1b[?62;4c",
    }
}

fn secondary(profile: Option<TerminalType>) -> Option<&'static str> {
    match profile {
        Some(TerminalType::Vt220) => Some("\x1b[>1;0;0c"),
        Some(TerminalType::Vt320) => Some("\x1b[>24;0;0c"),
        Some(
            TerminalType::Vt100
            | TerminalType::Vt102
            | TerminalType::Linux
            | TerminalType::Ansi
            | TerminalType::ScoAnsi,
        ) => None,
        _ => Some("\x1b[>0;136;0c"),
    }
}

fn report_mode(sequence: &[u8], screen: &vt100::Screen) -> Option<String> {
    let digits = std::str::from_utf8(sequence)
        .ok()?
        .strip_prefix("\x1b[")?
        .strip_suffix("$p")?;
    let (prefix, digits) = digits
        .strip_prefix('?')
        .map_or(("", digits), |digits| ("?", digits));
    let mode: u16 = digits.parse().ok()?;
    let value = screen
        .reported_mode(!prefix.is_empty(), mode)
        .map_or(0, |set| if set { 1 } else { 2 });
    Some(format!("\x1b[{prefix}{mode};{value}$y"))
}
fn directory(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?.strip_prefix("7;file://")?;
    let path = &text[text.find('/')?..];
    let mut decoded = Vec::new();
    let mut iter = path.bytes();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let hi = (iter.next()? as char).to_digit(16)?;
            let lo = (iter.next()? as char).to_digit(16)?;
            decoded.push((hi * 16 + lo) as u8);
        } else {
            decoded.push(byte);
        }
    }
    let path = String::from_utf8(decoded).ok()?;
    (!path.contains(['\0', '\r', '\n'])).then_some(path)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_profiles_use_their_native_cursor_and_erase_commands() {
        for profile in [
            TerminalType::Wyse50,
            TerminalType::Wyse60,
            TerminalType::Tvi910,
            TerminalType::Tvi925,
        ] {
            let mut parser = vt100::Parser::new(8, 80, 0);
            parser.enable_emulation();
            let mut control = Control::default();
            control.configure(profile);
            control.process(b"\x1b=!", &mut parser);
            control.process(b"#ABCD", &mut parser);
            assert_eq!(parser.screen().cell(1, 3).unwrap().contents(), "A");
            let actions = control.process(b"\x1b?\x1b=!%\x1bT", &mut parser);
            assert_eq!(actions.replies, ["!'\r"]);
            assert_eq!(parser.screen().cell(1, 4).unwrap().contents(), "B");
            assert!(!parser.screen().cell(1, 5).unwrap().has_contents());
        }
    }

    #[test]
    fn double_size_rows_and_sixel_leave_the_following_normal_line_unscaled() {
        use vt100::LineRendition::*;
        let mut parser = vt100::Parser::new(8, 10, 20);
        parser.enable_emulation();
        let mut control = Control::default();
        control.configure(TerminalType::Vt320);
        control.process(
            b"\x1b#6ABCDEZ\x1b[2;1H\x1b#3HI\x1b[3;1H\x1b#4HI\x1b[4;1Hnormal",
            &mut parser,
        );
        assert_eq!(parser.screen().line_rendition(0), DoubleWidth);
        assert_eq!(parser.screen().line_rendition(1), DoubleHeightTop);
        assert_eq!(parser.screen().line_rendition(2), DoubleHeightBottom);
        assert_eq!(parser.screen().line_rendition(3), Normal);
        assert_eq!(parser.screen().cell(0, 4).unwrap().contents(), "E");
        assert!(!parser.screen().cell(0, 5).unwrap().has_contents());
        control.process(b"\x1b[5;1H\x1bP9;1q\"1;1;2;6#1;2;100;0;0!2~", &mut parser);
        assert!(parser.take_sixel_images().is_empty());
        control.process(b"\x1b\\", &mut parser);
        let images = parser.take_sixel_images();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].size, [2, 6]);
        assert_eq!(images[0].row, 4);
        assert!(
            images[0]
                .pixels
                .iter()
                .all(|pixel| *pixel == [255, 0, 0, 255])
        );
        assert_eq!(parser.screen().line_rendition(3), Normal);
    }
    #[test]
    fn fragmented_controls_reply_using_current_cursor_and_decode_cwd() {
        let mut c = Control::default();
        let mut p = vt100::Parser::new(24, 80, 0);
        assert!(c.process(b"hello\x1b[", &mut p).replies.is_empty());
        assert_eq!(c.process(b"6n", &mut p).replies, ["\x1b[1;6R"]);
        assert_eq!(
            c.process(b"\x1b]7;file://host/home/%E4%B8%AD\x1b\\", &mut p)
                .directory
                .as_deref(),
            Some("/home/中")
        );
        assert_eq!(p.screen().contents(), "hello");
    }

    #[test]
    fn local_cursor_report_stays_at_last_column_until_wrap_occurs() {
        let mut control = Control::default();
        let mut parser = vt100::Parser::new(3, 8, 0);
        control.process(b"Pass: \r\nPS> pwd!", &mut parser);
        assert_eq!(
            control.process(b"\x1b[6n", &mut parser).replies,
            ["\x1b[2;8R"]
        );
        assert_eq!(
            control.process(b"x\x1b[6n", &mut parser).replies,
            ["\x1b[3;2R"]
        );
    }

    #[test]
    fn ssh_interrupt_places_the_next_prompt_below_the_echo() {
        for prompt_preamble in [b"".as_slice(), b"\x1b[?2004h"] {
            let mut control = Control::default();
            control.configure(TerminalType::Xterm256);
            let mut parser = vt100::Parser::new(6, 48, 20);
            control.process(b"streaming logs\r\n", &mut parser);
            parser.set_shell_interrupt_pending(true);
            control.process(b"last log\r\n^", &mut parser);
            control.process(b"C", &mut parser);
            assert_eq!(parser.screen().cursor_position(), (2, 2));
            for byte in prompt_preamble {
                control.process(&[*byte], &mut parser);
            }
            control.process(b"\x1b[32mhost$ \x1b[0m", &mut parser);
            assert_eq!(parser.screen().cursor_position(), (3, 6));
            assert_eq!(parser.screen().cell(3, 0).unwrap().contents(), "h");
            assert_eq!(
                parser.screen().cell(3, 0).unwrap().fgcolor(),
                vt100::Color::Idx(2)
            );
            control.process(b"echo ok\r\nok\r\nhost$ ", &mut parser);
            assert_eq!(
                parser.screen().contents(),
                "streaming logs\nlast log\n^C\nhost$ echo ok\nok\nhost$ "
            );
        }
    }

    #[test]
    fn ssh_interrupt_respects_remote_cursor_controls_and_unrelated_carets() {
        for (pending, output, expected) in [
            (true, "^C\r\nhost$ ", "^C\nhost$ "),
            (true, "^C\x1b[?2004h\r\nhost$ ", "^C\nhost$ "),
            (true, "^C\rhost$ ", "host$ "),
            (true, "^C\x1b[2Jhost$ ", "  host$ "),
            (true, "^Dtext", "^Dtext"),
            (false, "^Ctext", "^Ctext"),
            (true, "\x1b[?1049h^Ceditor", "^Ceditor"),
        ] {
            let mut control = Control::default();
            let mut parser = vt100::Parser::new(6, 48, 20);
            parser.set_shell_interrupt_pending(pending);
            control.process(output.as_bytes(), &mut parser);
            assert_eq!(parser.screen().contents(), expected, "{output:?}");
        }
    }
    #[test]
    fn malformed_or_large_osc_does_not_keep_growing() {
        let mut c = Control::default();
        let mut p = vt100::Parser::default();
        c.process(b"\x1b]7;", &mut p);
        c.process(&vec![b'x'; 9000], &mut p);
        assert!(c.sequence.len() <= 4096);
        assert_eq!(directory(b"7;file:///tmp/%00"), None);
    }

    #[test]
    fn newline_mode_returns_to_first_column_until_disabled() {
        let mut control = Control::default();
        let mut parser = vt100::Parser::new(10, 40, 0);

        control.process(b"a\x1b[2", &mut parser);
        control.process(b"0h\nb\x0bc\x0cd\r\ne", &mut parser);
        assert_eq!(parser.screen().contents(), "a\nb\nc\nd\ne");
        assert_eq!(parser.screen().cursor_position(), (4, 1));

        control.process(b"\x1b[20l\nf", &mut parser);
        assert_eq!(parser.screen().cursor_position(), (5, 2));

        control.process(b"\x1b[20h\x1bcg\nh", &mut parser);
        assert_eq!(parser.screen().cursor_position(), (1, 2));
    }

    #[test]
    fn vt320_uses_its_device_identity_charset_tab_stops_and_c1_modes() {
        let mut control = Control::default();
        let mut parser = vt100::Parser::new(4, 12, 0);
        parser.enable_emulation();
        control.configure(TerminalType::Vt320);
        assert_eq!(
            control.process(b"\x1b[c\x1b[>c", &mut parser).replies,
            ["\x1b[?63;22c", "\x1b[>24;0;0c"]
        );
        control.process(b"\x1b)0\x0elqk\x0f ", &mut parser);
        control.process("丛".as_bytes(), &mut parser);
        assert_eq!(parser.screen().contents(), "┌─┐ 丛");
        control.process(b"\x1b[2;1H\x1b[3g\x1b[2;6H\x1bH\x1b[2;1H\tX", &mut parser);
        assert_eq!(parser.screen().cell(1, 5).unwrap().contents(), "X");
        control.process(b"\x9b?7l\x1b[3;12HAB", &mut parser);
        assert_eq!(parser.screen().cell(2, 11).unwrap().contents(), "B");
        assert_eq!(
            control.process(b"\x9b?7$p", &mut parser).replies,
            ["\x1b[?7;2$y"]
        );
    }
}

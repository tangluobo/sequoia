//! Wyse and TeleVideo conversational terminal commands.
use tomato_core::ssh_terminal::TerminalType;
use vt100::Parser;

#[derive(Default)]
enum State {
    #[default]
    Text,
    Escape,
    Parameters {
        op: u8,
        len: usize,
        used: usize,
        bytes: [u8; 3],
    },
    Decimal {
        row: u16,
        value: u16,
        column: bool,
    },
    Status,
}

pub(super) struct Decoder {
    profile: TerminalType,
    state: State,
    graphics: bool,
}

impl Decoder {
    pub(super) fn new(profile: TerminalType) -> Self {
        Self {
            profile,
            state: State::Text,
            graphics: false,
        }
    }

    fn wyse(&self) -> bool {
        matches!(self.profile, TerminalType::Wyse50 | TerminalType::Wyse60)
    }

    pub(super) fn feed(&mut self, byte: u8, parser: &mut Parser, replies: &mut Vec<String>) {
        match std::mem::take(&mut self.state) {
            State::Text => match byte {
                27 => self.state = State::Escape,
                11 => parser.process(b"\x1b[A"),
                12 => parser.process(b"\x1b[C"),
                22 => parser.process(b"\x1b[B"),
                26 => parser.process(b"\x1b[2J\x1b[H"),
                30 => parser.process(b"\x1b[H"),
                0 | 14 | 15 | 16 | 17 | 19 | 20 => {}
                byte if self.graphics && byte.is_ascii_digit() => {
                    let symbols = ['└', '┘', '┌', '┐', '┬', '┤', '│', '┼', '┴', '├'];
                    let mut text = [0; 4];
                    parser.process(
                        symbols[usize::from(byte - b'0')]
                            .encode_utf8(&mut text)
                            .as_bytes(),
                    );
                }
                b':' if self.graphics => parser.process("─".as_bytes()),
                byte => parser.process(&[byte]),
            },
            State::Escape => self.escape(byte, parser, replies),
            State::Parameters {
                op,
                len,
                mut used,
                mut bytes,
            } => {
                if byte == 27 {
                    self.state = State::Escape;
                    return;
                }
                bytes[used] = byte;
                used += 1;
                if used == len {
                    self.parameters(op, bytes, parser);
                } else {
                    self.state = State::Parameters {
                        op,
                        len,
                        used,
                        bytes,
                    };
                }
            }
            State::Decimal { row, value, column } => match byte {
                b'0'..=b'9' => {
                    self.state = State::Decimal {
                        row,
                        value: value
                            .saturating_mul(10)
                            .saturating_add(u16::from(byte - b'0')),
                        column,
                    }
                }
                b'R' if !column => {
                    self.state = State::Decimal {
                        row: value,
                        value: 0,
                        column: true,
                    }
                }
                b'C' if column => address(parser, row.max(1), value.max(1)),
                27 => self.state = State::Escape,
                _ => {}
            },
            State::Status => {
                if byte == 27 {
                    self.state = State::Escape;
                } else if byte != 13 {
                    self.state = State::Status;
                }
            }
        }
    }

    fn escape(&mut self, byte: u8, parser: &mut Parser, replies: &mut Vec<String>) {
        let params = |len| State::Parameters {
            op: byte,
            len,
            used: 0,
            bytes: [0; 3],
        };
        match byte {
            b'=' => self.state = params(2),
            b'-' => self.state = params(3),
            b'a' if self.wyse() => {
                self.state = State::Decimal {
                    row: 0,
                    value: 0,
                    column: false,
                }
            }
            b'[' | b']' if !self.wyse() => self.state = params(1),
            b'G' | b'H' | b'.' | b'`' | b'A' | b'c' | b'd' | b'e' | b'w' => self.state = params(1),
            b'F' if self.wyse() => self.state = State::Status,
            b'f' if !self.wyse() => self.state = State::Status,
            b'%' | b'(' => {
                self.graphics = false;
                parser.process(b"\x1b[0m");
            }
            b'$' => self.graphics = true,
            b'0' | b'3' => parser.process(b"\x1b[3g"),
            b'1' => parser.process(b"\x1bH"),
            b'2' => parser.process(b"\x1b[0g"),
            b'I' => parser.process(b"\x1b[Z"),
            b'+' | b'*' | b',' => parser.process(b"\x1b[2J\x1b[H"),
            b'{' => parser.process(b"\x1b[H"),
            b'T' | b't' => parser.process(b"\x1b[K"),
            b'Y' | b'y' => parser.process(b"\x1b[J"),
            b'E' => parser.process(b"\x1b[L"),
            b'R' => parser.process(b"\x1b[M"),
            b'W' => parser.process(b"\x1b[P"),
            b'Q' => parser.process(b"\x1b[@"),
            b'q' => parser.process(b"\x1b[4h"),
            b'r' => parser.process(b"\x1b[4l"),
            b'j' => parser.process(b"\x1bM"),
            b'?' | b'/' => {
                let (row, col) = parser.screen().reported_cursor_position();
                let mut value = String::new();
                if byte == b'/' {
                    value.push('0');
                }
                value.push(char::from(u8::try_from(row.min(94) + 32).unwrap_or(b' ')));
                value.push(char::from(u8::try_from(col.min(94) + 32).unwrap_or(b' ')));
                value.push('\r');
                replies.push(value);
            }
            b' ' => replies.push(self.profile.name().to_ascii_uppercase() + "\r"),
            _ => {}
        }
    }

    fn parameters(&mut self, op: u8, bytes: [u8; 3], parser: &mut Parser) {
        let coordinate = |byte: u8| u16::from(byte.saturating_sub(32)) + 1;
        match op {
            b'=' => address(parser, coordinate(bytes[0]), coordinate(bytes[1])),
            b'-' => address(parser, coordinate(bytes[1]), coordinate(bytes[2])),
            b'[' => parser.process(format!("\x1b[{}d", coordinate(bytes[0])).as_bytes()),
            b']' => parser.process(format!("\x1b[{}G", coordinate(bytes[0])).as_bytes()),
            b'G' => {
                let flags = bytes[0] & 0x0f;
                parser.process(b"\x1b[0m");
                if flags & 4 != 0 {
                    parser.process(b"\x1b[7m");
                }
                if flags & 8 != 0 {
                    parser.process(b"\x1b[4m");
                }
            }
            b'H' => self.graphics = bytes[0] == 2,
            b'c' if bytes[0] == b'E' => self.graphics = true,
            b'c' if bytes[0] == b'D' => self.graphics = false,
            b'd' if bytes[0] == b'/' => parser.process(b"\x1b[?7h"),
            b'd' if bytes[0] == b'.' => parser.process(b"\x1b[?7l"),
            b'`' if bytes[0] == b'0' => parser.process(b"\x1b[?25l"),
            b'`' if bytes[0] == b'1' => parser.process(b"\x1b[?25h"),
            b'.' if bytes[0] == b'0' => parser.process(b"\x1b[?25l"),
            b'.' => parser.process(b"\x1b[?25h"),
            _ => {}
        }
    }
}

fn address(parser: &mut Parser, row: u16, col: u16) {
    parser.process(format!("\x1b[{row};{col}H").as_bytes());
}

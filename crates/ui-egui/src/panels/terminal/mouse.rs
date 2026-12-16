//! Xterm mouse reports, enabled only after the remote program requests them.
use egui::{Event, Modifiers, PointerButton, Pos2, Response, Ui};
use vt100::{MouseProtocolEncoding as Encoding, MouseProtocolMode as Mode};

#[derive(Default)]
pub(crate) struct State {
    down: Option<u8>,
    last_motion: Option<(u16, u16)>,
}

pub(super) struct Protocol {
    pub mode: Mode,
    pub encoding: Encoding,
    pub report_wheel: bool,
}

impl State {
    pub(super) fn report(
        &mut self,
        ui: &Ui,
        response: &Response,
        protocol: Protocol,
        locate: impl Fn(Pos2) -> (u16, u16),
    ) -> Vec<u8> {
        if !response.contains_pointer() && self.down.is_none() {
            self.last_motion = None;
            return Vec::new();
        }
        ui.input(|input| {
            let mut bytes = Vec::new();
            for event in &input.events {
                if bytes.len() >= 1024 {
                    break;
                }
                match event {
                    Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    } => {
                        let button = match button {
                            PointerButton::Primary => 0,
                            PointerButton::Middle => 1,
                            PointerButton::Secondary => 2,
                            _ => continue,
                        };
                        if *pressed
                            && !modifiers.shift
                            && response.contains_pointer()
                            && response.rect.contains(*pos)
                        {
                            self.down = Some(button);
                            self.last_motion = Some(locate(*pos));
                            protocol.write(&mut bytes, button, locate(*pos), *modifiers, false);
                        } else if !pressed && self.down == Some(button) {
                            self.down = None;
                            self.last_motion = None;
                            if protocol.mode != Mode::Press {
                                protocol.write(&mut bytes, button, locate(*pos), *modifiers, true);
                            }
                        }
                    }
                    Event::PointerMoved(pos)
                        if !input.modifiers.shift
                            && (protocol.mode == Mode::AnyMotion
                                || (protocol.mode == Mode::ButtonMotion
                                    && self.down.is_some()))
                            && (self.down.is_some() || response.rect.contains(*pos)) =>
                    {
                        let position = locate(*pos);
                        if self.last_motion != Some(position) {
                            self.last_motion = Some(position);
                            protocol.write(
                                &mut bytes,
                                32 + self.down.unwrap_or(3),
                                position,
                                input.modifiers,
                                false,
                            );
                        }
                    }
                    Event::MouseWheel {
                        delta, modifiers, ..
                    } if protocol.report_wheel
                        && !modifiers.shift
                        && protocol.mode != Mode::Press
                        && response.contains_pointer()
                        && delta.y != 0.0 =>
                    {
                        if let Some(pos) = input.pointer.hover_pos() {
                            protocol.write(
                                &mut bytes,
                                if delta.y > 0.0 { 64 } else { 65 },
                                locate(pos),
                                *modifiers,
                                false,
                            );
                        }
                    }
                    Event::PointerGone => {
                        self.down = None;
                        self.last_motion = None;
                    }
                    _ => {}
                }
            }
            bytes
        })
    }
}

impl Protocol {
    fn write(
        &self,
        bytes: &mut Vec<u8>,
        button: u8,
        (row, col): (u16, u16),
        modifiers: Modifiers,
        release: bool,
    ) {
        let flags = if self.mode == Mode::Press {
            0
        } else {
            8 * u8::from(modifiers.alt) + 16 * u8::from(modifiers.ctrl)
        };
        let x = col + 1;
        let y = row + 1;
        match self.encoding {
            Encoding::Sgr => {
                let code = button + flags;
                let end = if release { 'm' } else { 'M' };
                bytes.extend_from_slice(format!("\x1b[<{code};{x};{y}{end}").as_bytes());
            }
            Encoding::Default if x <= 223 && y <= 223 => {
                let code = if release { 3 } else { button } + flags;
                bytes.extend_from_slice(&[
                    27,
                    b'[',
                    b'M',
                    32 + code,
                    u8::try_from(x + 32).unwrap(),
                    u8::try_from(y + 32).unwrap(),
                ]);
            }
            Encoding::Utf8 if x <= 2015 && y <= 2015 => {
                let code = if release { 3 } else { button } + flags;
                bytes.extend_from_slice(&[27, b'[', b'M', 32 + code]);
                for coord in [x, y] {
                    let mut buffer = [0; 4];
                    bytes.extend_from_slice(
                        char::from_u32(u32::from(coord + 32))
                            .unwrap()
                            .encode_utf8(&mut buffer)
                            .as_bytes(),
                    );
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr_reports_press_and_release_with_one_based_coordinates() {
        let protocol = Protocol {
            mode: Mode::ButtonMotion,
            encoding: Encoding::Sgr,
            report_wheel: true,
        };
        let mut bytes = Vec::new();
        protocol.write(&mut bytes, 0, (4, 9), Modifiers::CTRL, false);
        protocol.write(&mut bytes, 0, (4, 9), Modifiers::NONE, true);
        assert_eq!(bytes, b"\x1b[<16;10;5M\x1b[<0;10;5m");
    }
}

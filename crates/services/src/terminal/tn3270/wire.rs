//! Telnet framing and basic TN3270/TN3270E terminal negotiation.
use anyhow::{Result, ensure};

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const EOR: u8 = 239;
const SE: u8 = 240;
const BINARY: u8 = 0;
const TTYPE: u8 = 24;
const END_OF_RECORD: u8 = 25;
const TN3270E: u8 = 40;
const TERMINAL: &[u8] = b"IBM-3278-2";

#[derive(Default)]
enum State {
    #[default]
    Data,
    Command,
    Option(u8),
    Sub,
    SubIac,
}

#[derive(Default)]
pub(super) struct Wire {
    state: State,
    record: Vec<u8>,
    sub: Vec<u8>,
    local: OptionBits,
    peer: OptionBits,
    extended: bool,
    device_type: bool,
}

#[derive(Default)]
struct OptionBits(u64);

impl OptionBits {
    fn has(&self, index: u8) -> bool {
        self.0 & (1 << index) != 0
    }

    fn update(&mut self, index: u8, enabled: bool) -> bool {
        let previous = self.has(index);
        if enabled {
            self.0 |= 1 << index;
        } else {
            self.0 &= !(1 << index);
        }
        previous != enabled
    }
}

impl Wire {
    pub(super) fn ready(&self) -> bool {
        self.extended
            || (self.local.has(BINARY)
                && self.peer.has(BINARY)
                && self.local.has(END_OF_RECORD)
                && self.peer.has(END_OF_RECORD))
    }

    pub(super) fn feed(
        &mut self,
        bytes: &[u8],
        responses: &mut Vec<u8>,
        records: &mut Vec<Vec<u8>>,
    ) -> Result<()> {
        for &byte in bytes {
            self.state = match std::mem::take(&mut self.state) {
                State::Data if byte == IAC => State::Command,
                State::Data => {
                    self.data(byte)?;
                    State::Data
                }
                State::Command => match byte {
                    IAC => {
                        self.data(byte)?;
                        State::Data
                    }
                    EOR => {
                        let mut record = std::mem::take(&mut self.record);
                        if self.extended {
                            // Only 3270-DATA records are interpreted as a presentation stream.
                            if record.len() >= 5 && record[0] == 0 {
                                record.drain(..5);
                                records.push(record);
                            }
                        } else if self.ready() && !record.is_empty() {
                            records.push(record);
                        }
                        State::Data
                    }
                    SB => {
                        self.sub.clear();
                        State::Sub
                    }
                    DO | DONT | WILL | WONT => State::Option(byte),
                    _ => State::Data,
                },
                State::Option(command) => {
                    self.option(command, byte, responses);
                    State::Data
                }
                State::Sub if byte == IAC => State::SubIac,
                State::Sub => {
                    if self.sub.len() < 1024 {
                        self.sub.push(byte);
                    }
                    State::Sub
                }
                State::SubIac if byte == IAC => {
                    if self.sub.len() < 1024 {
                        self.sub.push(byte);
                    }
                    State::Sub
                }
                State::SubIac if byte == SE => {
                    self.subnegotiation(responses);
                    State::Data
                }
                State::SubIac => State::Data,
            };
        }
        Ok(())
    }

    fn data(&mut self, byte: u8) -> Result<()> {
        if !self.ready() {
            return Ok(());
        }
        ensure!(self.record.len() < 128 * 1024, "TN3270 记录超过允许的长度");
        self.record.push(byte);
        Ok(())
    }

    fn option(&mut self, command: u8, option: u8, responses: &mut Vec<u8>) {
        let enabled = matches!(command, DO | WILL);
        let local = matches!(command, DO | DONT);
        let supported = matches!(option, BINARY | END_OF_RECORD | 3)
            || (local && matches!(option, TTYPE | TN3270E));
        if !supported {
            if enabled {
                responses.extend_from_slice(&[IAC, if local { WONT } else { DONT }, option]);
            }
            return;
        }
        let bits = if local {
            &mut self.local
        } else {
            &mut self.peer
        };
        if bits.update(option, enabled) {
            let response = match (local, enabled) {
                (true, true) => WILL,
                (false, true) => DO,
                (true, false) => WONT,
                (false, false) => DONT,
            };
            responses.extend_from_slice(&[IAC, response, option]);
        }
        if option == TN3270E && !enabled {
            self.extended = false;
            self.device_type = false;
        }
    }

    fn subnegotiation(&mut self, responses: &mut Vec<u8>) {
        match self.sub.as_slice() {
            [TTYPE, 1] if self.local.has(TTYPE) => {
                responses.extend_from_slice(&[IAC, SB, TTYPE, 0]);
                responses.extend_from_slice(TERMINAL);
                responses.extend_from_slice(&[IAC, SE]);
            }
            [TN3270E, 8, 2] if self.local.has(TN3270E) => {
                responses.extend_from_slice(&[IAC, SB, TN3270E, 2, 7]);
                responses.extend_from_slice(TERMINAL);
                responses.extend_from_slice(b"-E");
                responses.extend_from_slice(&[IAC, SE]);
            }
            [TN3270E, 2, 4, ..] if self.local.has(TN3270E) => {
                self.device_type = true;
                responses.extend_from_slice(&[IAC, SB, TN3270E, 3, 7, IAC, SE]);
            }
            [TN3270E, 2, 6, ..] => {
                self.local.update(TN3270E, false);
                self.device_type = false;
                self.extended = false;
                responses.extend_from_slice(&[IAC, WONT, TN3270E]);
            }
            [TN3270E, 3, 7, ..] if self.device_type => {
                self.extended = true;
                responses.extend_from_slice(&[IAC, SB, TN3270E, 3, 4, IAC, SE]);
            }
            [TN3270E, 3, 4] if self.device_type => self.extended = true,
            _ => {}
        }
    }

    pub(super) fn frame(&self, record: &[u8], output: &mut Vec<u8>) {
        if self.extended {
            output.extend_from_slice(&[0; 5]);
        }
        for &byte in record {
            output.push(byte);
            if byte == IAC {
                output.push(byte);
            }
        }
        output.extend_from_slice(&[IAC, EOR]);
    }
}

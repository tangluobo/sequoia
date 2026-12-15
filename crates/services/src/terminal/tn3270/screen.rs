//! IBM 3270 Model 2 presentation space and field editing.
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, fmt::Write};

use super::ebcdic::CP037;

pub(super) const COLS: usize = 80;
pub(super) const ROWS: usize = 24;
const SIZE: usize = COLS * ROWS;
const ADDRESS: [u8; 64] = [
    0x40, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0x4a, 0x4b, 0x4c, 0x4d, 0x4e, 0x4f,
    0x50, 0xd1, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0x5a, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f,
    0x60, 0x61, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0x6a, 0x6b, 0x6c, 0x6d, 0x6e, 0x6f,
    0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0x7a, 0x7b, 0x7c, 0x7d, 0x7e, 0x7f,
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Style {
    color: u8,
    highlight: u8,
}

#[derive(Clone, Copy, Default)]
struct Cell {
    byte: u8,
    style: Style,
}

#[derive(Default, Clone, Copy)]
struct Field {
    flags: u8,
    style: Style,
}

impl Field {
    fn protected(self) -> bool {
        self.flags & 0x20 != 0
    }
    fn hidden(self) -> bool {
        self.flags & 0x0c == 0x0c
    }
}

pub(super) struct Screen {
    cells: Box<[Cell; SIZE]>,
    fields: BTreeMap<usize, Field>,
    cursor: usize,
    address: usize,
    keyboard_locked: bool,
    unformatted_modified: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            cells: Box::new([Cell::default(); SIZE]),
            fields: BTreeMap::new(),
            cursor: 0,
            address: 0,
            keyboard_locked: true,
            unformatted_modified: false,
        }
    }
}

impl Screen {
    pub(super) fn record(&mut self, bytes: &[u8]) -> Result<Option<Vec<u8>>> {
        let (&command, rest) = bytes.split_first().context("TN3270 记录为空")?;
        match command {
            0xf1 | 0x01 | 0xf5 | 0x05 | 0x7e | 0x0d => {
                let (&wcc, mut input) = rest.split_first().context("TN3270 写入缺少 WCC")?;
                if !matches!(command, 0xf1 | 0x01) {
                    self.erase();
                }
                self.address = self.cursor;
                if wcc & 1 != 0 {
                    self.reset_modified();
                }
                if wcc & 2 != 0 {
                    self.keyboard_locked = false;
                }
                let mut style = Style::default();
                while let Some((&order, tail)) = input.split_first() {
                    input = tail;
                    match order {
                        0x11 => self.address = take_address(&mut input)?,
                        0x13 => self.cursor = self.address,
                        0x1d => {
                            let flags = take_byte(&mut input)?;
                            self.put_field(Field {
                                flags,
                                style: Style::default(),
                            });
                        }
                        0x29 => {
                            let mut field = Field::default();
                            read_attributes(&mut input, &mut field.flags, &mut field.style)?;
                            self.put_field(field);
                        }
                        0x2c => {
                            let mut field =
                                self.fields.get(&self.address).copied().unwrap_or_default();
                            read_attributes(&mut input, &mut field.flags, &mut field.style)?;
                            if let Some(current) = self.fields.get_mut(&self.address) {
                                *current = field;
                            }
                        }
                        0x28 => {
                            let kind = take_byte(&mut input)?;
                            let value = take_byte(&mut input)?;
                            set_style(&mut style, kind, value);
                        }
                        0x3c => {
                            let end = take_address(&mut input)?;
                            let mut byte = take_byte(&mut input)?;
                            if byte == 0x08 {
                                byte = take_byte(&mut input)?;
                            }
                            for _ in 0..distance(self.address, end) {
                                self.put(byte, style);
                            }
                        }
                        0x12 => {
                            let end = take_address(&mut input)?;
                            while self.address != end {
                                if self.editable(self.address) {
                                    self.cells[self.address] = Cell::default();
                                }
                                self.address = (self.address + 1) % SIZE;
                            }
                        }
                        0x05 => self.address = self.tab(self.address, false),
                        0x08 => self.put(take_byte(&mut input)?, style),
                        byte => self.put(byte, style),
                    }
                }
                Ok(None)
            }
            0x6f | 0x0f => {
                for index in 0..SIZE {
                    if self.editable(index) {
                        self.cells[index] = Cell::default();
                    }
                }
                self.reset_modified();
                self.cursor = self.tab(SIZE - 1, false);
                self.keyboard_locked = false;
                Ok(None)
            }
            0xf2 | 0x02 => Ok(Some(self.read_buffer())),
            0xf6 | 0x06 | 0x6e | 0x0e => Ok(Some(self.read_modified(0x60))),
            0xf3 | 0x03 => Ok(query_reply(rest)),
            _ => Ok(None),
        }
    }

    fn erase(&mut self) {
        self.cells.fill(Cell::default());
        self.fields.clear();
        self.cursor = 0;
        self.address = 0;
        self.unformatted_modified = false;
    }

    fn reset_modified(&mut self) {
        for field in self.fields.values_mut() {
            field.flags &= !1;
        }
        self.unformatted_modified = false;
    }

    fn put(&mut self, byte: u8, style: Style) {
        self.fields.remove(&self.address);
        self.cells[self.address] = Cell { byte, style };
        self.address = (self.address + 1) % SIZE;
    }

    fn put_field(&mut self, field: Field) {
        let address = self.address;
        self.put(0, Style::default());
        self.fields.insert(address, field);
    }

    fn field(&self, index: usize) -> Option<(usize, Field)> {
        self.fields
            .range(..=index)
            .next_back()
            .or_else(|| self.fields.last_key_value())
            .map(|(&address, &field)| (address, field))
    }

    fn editable(&self, index: usize) -> bool {
        !self.fields.contains_key(&index)
            && self
                .field(index)
                .is_none_or(|(_, field)| !field.protected())
    }

    fn tab(&self, current: usize, backwards: bool) -> usize {
        if self.fields.is_empty() {
            return if backwards {
                (current + SIZE - 8) % SIZE
            } else {
                (current + 8) % SIZE
            };
        }
        for distance in 1..=SIZE {
            let target = if backwards {
                (current + SIZE - distance) % SIZE
            } else {
                (current + distance) % SIZE
            };
            let start = (target + SIZE - 1) % SIZE;
            if self
                .fields
                .get(&start)
                .is_some_and(|field| !field.protected())
                && !self.fields.contains_key(&target)
            {
                return target;
            }
        }
        current
    }

    fn edit(&mut self, position: usize, byte: u8) {
        self.cells[position].byte = byte;
        if let Some((address, _)) = self.field(position) {
            if let Some(field) = self.fields.get_mut(&address) {
                field.flags |= 1;
            }
        } else {
            self.unformatted_modified = true;
        }
    }

    pub(super) fn input(&mut self, input: &[u8]) -> Option<Vec<u8>> {
        if input == b"\x1b" {
            self.erase();
            self.keyboard_locked = true;
            return Some(vec![0x6d]); // Clear is a short read.
        }
        if self.keyboard_locked {
            return None;
        }
        let key = match input {
            b"\r" | b"\n" => Some(0x7d),
            b"\x1bOP" => Some(0xf1),
            b"\x1bOQ" => Some(0xf2),
            b"\x1bOR" => Some(0xf3),
            b"\x1bOS" => Some(0xf4),
            b"\x1b[15~" => Some(0xf5),
            b"\x1b[17~" => Some(0xf6),
            b"\x1b[18~" => Some(0xf7),
            b"\x1b[19~" => Some(0xf8),
            b"\x1b[20~" => Some(0xf9),
            b"\x1b[21~" => Some(0x7a),
            b"\x1b[23~" => Some(0x7b),
            b"\x1b[24~" => Some(0x7c),
            _ => None,
        };
        if let Some(aid) = key {
            self.keyboard_locked = true;
            return Some(self.read_modified(aid));
        }
        let current = self.cursor;
        match input {
            b"\t" => self.cursor = self.tab(current, false),
            b"\x1b[Z" => self.cursor = self.tab(current, true),
            b"\x1b[A" => self.cursor = (current + SIZE - COLS) % SIZE,
            b"\x1b[B" => self.cursor = (current + COLS) % SIZE,
            b"\x1b[C" => self.cursor = (current + 1) % SIZE,
            b"\x1b[D" => self.cursor = (current + SIZE - 1) % SIZE,
            b"\x1b[H" => self.cursor = self.tab(SIZE - 1, false),
            b"\x1b[F" => self.cursor = current / COLS * COLS + COLS - 1,
            b"\x08" | b"\x7f" => {
                let previous = (current + SIZE - 1) % SIZE;
                if self.editable(previous) {
                    self.cursor = previous;
                    self.edit(previous, 0);
                }
            }
            b"\x1b[3~" => {
                if self.editable(current) {
                    self.edit(current, 0);
                }
            }
            bytes if !bytes.starts_with(&[27]) => {
                if let Ok(text) = std::str::from_utf8(bytes) {
                    for character in text.chars() {
                        if character.is_control() || !self.editable(self.cursor) {
                            continue;
                        }
                        if self
                            .field(self.cursor)
                            .is_some_and(|(_, field)| field.flags & 0x10 != 0)
                            && !character.is_ascii_digit()
                            && !matches!(character, '.' | '-' | ' ')
                        {
                            continue;
                        }
                        if let Some(byte) = CP037
                            .iter()
                            .position(|c| *c == character)
                            .and_then(|index| u8::try_from(index).ok())
                        {
                            self.edit(self.cursor, byte);
                            self.cursor = (self.cursor + 1) % SIZE;
                            if !self.editable(self.cursor) {
                                self.cursor = self.tab((self.cursor + SIZE - 1) % SIZE, false);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn read_modified(&self, aid: u8) -> Vec<u8> {
        let mut response = vec![aid];
        response.extend(encode_address(self.cursor));
        if self.fields.is_empty() && self.unformatted_modified {
            response.extend(
                self.cells
                    .iter()
                    .filter_map(|cell| (cell.byte != 0).then_some(cell.byte)),
            );
        }
        let mut fields = self.fields.iter().peekable();
        while let Some((&start, field)) = fields.next() {
            if field.flags & 1 == 0 {
                continue;
            }
            let next = fields
                .peek()
                .map(|pair| *pair.0)
                .or_else(|| self.fields.first_key_value().map(|(&index, _)| index))
                .unwrap_or(0);
            let start = (start + 1) % SIZE;
            response.push(0x11);
            response.extend(encode_address(start));
            let data =
                (0..distance(start, next)).map(|offset| self.cells[(start + offset) % SIZE].byte);
            response.extend(data.filter(|byte| *byte != 0));
        }
        response
    }

    fn read_buffer(&self) -> Vec<u8> {
        let mut response = vec![0x60];
        response.extend(encode_address(self.cursor));
        for (index, cell) in self.cells.iter().enumerate() {
            if let Some(field) = self.fields.get(&index) {
                response.extend([0x1d, ADDRESS[usize::from(field.flags & 0x3f)]]);
            } else {
                response.push(cell.byte);
            }
        }
        response
    }

    pub(super) fn display(&self) -> Vec<u8> {
        let mut output = String::with_capacity(SIZE + ROWS * 12);
        output.push_str("\x1b[0m\x1b[2J\x1b[H");
        let mut last = (Style::default(), false);
        let mut field = self
            .fields
            .last_key_value()
            .map_or(Field::default(), |(_, field)| *field);
        for (index, cell) in self.cells.iter().enumerate() {
            if index != 0 && index.is_multiple_of(COLS) {
                let _ = write!(output, "\x1b[{};1H", index / COLS + 1);
            }
            let attribute = self.fields.get(&index);
            if let Some(attribute) = attribute {
                field = *attribute;
            }
            let style = Style {
                color: if cell.style.color == 0 {
                    field.style.color
                } else {
                    cell.style.color
                },
                highlight: if cell.style.highlight == 0 {
                    field.style.highlight
                } else {
                    cell.style.highlight
                },
            };
            let protected = field.protected();
            if last != (style, protected) {
                output.push_str("\x1b[0m");
                match style.color {
                    0xf1 => output.push_str("\x1b[34m"),
                    0xf2 => output.push_str("\x1b[31m"),
                    0xf3 => output.push_str("\x1b[35m"),
                    0xf4 => output.push_str("\x1b[32m"),
                    0xf5 => output.push_str("\x1b[36m"),
                    0xf6 => output.push_str("\x1b[33m"),
                    0xf7 => output.push_str("\x1b[37m"),
                    _ if protected => output.push_str("\x1b[34m"),
                    _ => output.push_str("\x1b[32m"),
                }
                match style.highlight {
                    0xf2 => output.push_str("\x1b[7m"),
                    0xf4 => output.push_str("\x1b[4m"),
                    _ => {}
                }
                last = (style, protected);
            }
            let character = CP037[usize::from(cell.byte)];
            output.push(
                if field.hidden() || attribute.is_some() || character.is_control() {
                    ' '
                } else {
                    character
                },
            );
        }
        let _ = write!(
            output,
            "\x1b[0m\x1b[{};{}H",
            self.cursor / COLS + 1,
            self.cursor % COLS + 1
        );
        output.into_bytes()
    }
}

fn distance(start: usize, end: usize) -> usize {
    (end + SIZE - start) % SIZE
}

fn take_byte(data: &mut &[u8]) -> Result<u8> {
    let (&byte, rest) = data.split_first().context("TN3270 命令参数不完整")?;
    *data = rest;
    Ok(byte)
}

fn take_address(data: &mut &[u8]) -> Result<usize> {
    let high = take_byte(data)?;
    let low = take_byte(data)?;
    let value = if high & 0xc0 == 0 {
        usize::from(high & 0x3f) * 256 + usize::from(low)
    } else {
        usize::from(high & 0x3f) * 64 + usize::from(low & 0x3f)
    };
    ensure!(value < SIZE, "TN3270 缓冲区地址超出显示区域");
    Ok(value)
}

fn encode_address(value: usize) -> [u8; 2] {
    [ADDRESS[value / 64], ADDRESS[value % 64]]
}

fn set_style(style: &mut Style, kind: u8, value: u8) {
    match kind {
        0 => *style = Style::default(),
        0x41 => style.highlight = value,
        0x42 => style.color = value,
        _ => {}
    }
}

fn read_attributes(data: &mut &[u8], flags: &mut u8, style: &mut Style) -> Result<()> {
    for _ in 0..take_byte(data)? {
        let kind = take_byte(data)?;
        let value = take_byte(data)?;
        if kind == 0xc0 {
            *flags = value;
        } else {
            set_style(style, kind, value);
        }
    }
    Ok(())
}

fn query_reply(data: &[u8]) -> Option<Vec<u8>> {
    let mut fields = data;
    while let Some(length) = fields.first_chunk::<2>() {
        let length = u16::from_be_bytes(*length);
        let length = if length == 0 {
            fields.len()
        } else {
            usize::from(length)
        };
        if length < 3 || length > fields.len() {
            return None;
        }
        let (field, rest) = fields.split_at(length);
        if matches!(field, [_, _, 1, 0xff, 2 | 3, ..]) {
            // Query Reply Summary, Usable Area (80x24, 12/14-bit addressing).
            return Some(vec![
                0x88, 0, 5, 0x81, 0x80, 0x81, 0, 23, 0x81, 0x81, 0x01, 0x00, 0x00, 80, 0x00, 24,
                0x00, 0x00, 0x01, 0x00, 96, 0x00, 0x01, 0x00, 96, 8, 16, 0x07, 0x80,
            ]);
        }
        fields = rest;
    }
    None
}

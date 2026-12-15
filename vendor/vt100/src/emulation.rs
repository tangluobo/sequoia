//! Additional ANSI and DEC state for SSH terminal profiles.

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Charset {
    sets: [u8; 4],
    pub active: usize,
    pub single: Option<usize>,
}

impl Charset {
    pub fn designate(&mut self, index: usize, set: u8) {
        self.sets[index] = set;
    }

    pub fn translate(&mut self, character: char) -> char {
        if !(' '..='~').contains(&character) {
            return character;
        }
        let index = self.single.take().unwrap_or(self.active);
        match self.sets[index] {
            b'A' if character == '#' => '£',
            b'0' if character >= '_' => {
                const DEC: [char; 32] = [
                    ' ', '◆', '▒', '␉', '␌', '␍', '␊', '°', '±', '␤', '␋', '┘', '┐', '┌', '└', '┼',
                    '⎺', '⎻', '─', '⎼', '⎽', '├', '┤', '┴', '┬', '│', '≤', '≥', 'π', '≠', '£', '·',
                ];
                usize::try_from(u32::from(character) - u32::from('_'))
                    .ok()
                    .and_then(|offset| DEC.get(offset))
                    .copied()
                    .unwrap_or(character)
            }
            _ => character,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Emulation {
    pub charset: Charset,
    pub saved_charset: Charset,
    pub wrap: bool,
    pub saved_wrap: bool,
    pub insert: bool,
    tabs: Vec<bool>,
}

impl Emulation {
    pub fn new(cols: u16) -> Self {
        Self {
            charset: Charset::default(),
            saved_charset: Charset::default(),
            wrap: true,
            saved_wrap: true,
            insert: false,
            tabs: (0..cols).map(|col| col > 0 && col % 8 == 0).collect(),
        }
    }

    pub fn resize(&mut self, cols: u16) {
        let old = self.tabs.len();
        self.tabs
            .extend((old..usize::from(cols)).map(|col| col > 0 && col % 8 == 0));
    }

    pub fn set_tab(&mut self, col: u16, set: bool) {
        if let Some(tab) = self.tabs.get_mut(usize::from(col)) {
            *tab = set;
        }
    }

    pub fn clear_tabs(&mut self) {
        self.tabs.fill(false);
    }

    pub fn move_tabs(&self, col: u16, cols: u16, count: u16, backwards: bool) -> u16 {
        let limit = cols.saturating_sub(1);
        let col = col.min(limit);
        let steps = (0..cols).filter(|index| self.tabs[usize::from(*index)]);
        let offset = usize::from(count.saturating_sub(1));
        if backwards {
            steps
                .rev()
                .filter(|index| *index < col)
                .nth(offset)
                .unwrap_or(0)
        } else {
            steps
                .filter(|index| *index > col)
                .nth(offset)
                .unwrap_or(limit)
        }
    }
}

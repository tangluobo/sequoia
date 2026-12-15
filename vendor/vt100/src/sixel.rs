//! Bounded DEC Sixel raster decoder.
use std::sync::Arc;

pub(crate) const MAX_COMMAND_BYTES: usize = 2 * 1024 * 1024;
const MAX_PIXELS: usize = 2 * 1024 * 1024;
const MAX_SIDE: usize = 2048;

#[derive(Clone, Debug)]
pub(crate) struct Dcs {
    pub data: Vec<u8>,
    pub transparent: bool,
    pub aspect: (usize, usize),
}

/// One decoded Sixel image anchored to a terminal row.
#[derive(Clone, Debug)]
pub struct SixelImage {
    /// Absolute terminal row ID at the top of the raster.
    pub row: u64,
    /// Starting logical column of the raster.
    pub column: u16,
    /// Raster width and height in pixels.
    pub size: [usize; 2],
    /// Straight alpha RGBA pixels in row-major order.
    pub pixels: Arc<[[u8; 4]]>,
}

struct Walker<'a> {
    data: &'a [u8],
    size: [usize; 2],
    x: usize,
    y: usize,
    palette: [[u8; 4]; 256],
    selected: usize,
    aspect: (usize, usize),
    work: usize,
}

impl<'a> Walker<'a> {
    fn new(
        data: &'a [u8],
        aspect: (usize, usize),
        background: [u8; 4],
        foreground: [u8; 4],
    ) -> Self {
        let mut palette = [[0, 0, 0, 255]; 256];
        palette[0] = background;
        palette[1] = foreground;
        for (index, color) in palette[2..16].iter_mut().enumerate() {
            let number = u8::try_from(index + 2).unwrap_or_default();
            let level = if number & 8 != 0 { 255 } else { 170 };
            *color = [
                u8::from(number & 1 != 0) * level,
                u8::from(number & 2 != 0) * level,
                u8::from(number & 4 != 0) * level,
                255,
            ];
        }
        Self {
            data,
            size: [0; 2],
            x: 0,
            y: 0,
            palette,
            selected: 1,
            aspect,
            work: 0,
        }
    }

    fn walk(&mut self, mut band: impl FnMut(usize, usize, usize, u8, [u8; 4])) -> Option<()> {
        while let Some((&command, suffix)) = self.data.split_first() {
            self.data = suffix;
            match command {
                b'#' => {
                    let params = self.params();
                    self.selected = usize::from(params[0]).min(self.palette.len() - 1);
                    if let [_, 2, r, g, b] = params {
                        let level = |value: u16| {
                            u8::try_from(value.min(100) * 255 / 100).unwrap_or_default()
                        };
                        self.palette[self.selected] = [level(r), level(g), level(b), 255];
                    } else if let [_, 1, hue, light, saturation] = params {
                        self.palette[self.selected] = hls(hue, light, saturation);
                    }
                }
                b'"' => {
                    let [numerator, denominator, width, height, _] = self.params();
                    if numerator > 0 && denominator > 0 {
                        self.aspect = (usize::from(numerator), usize::from(denominator));
                    }
                    self.size[0] = self.size[0].max(usize::from(width));
                    self.size[1] = self.size[1].max(usize::from(height));
                }
                b'$' => self.x = 0,
                b'-' => {
                    self.x = 0;
                    self.y = self.y.checked_add(6)?;
                }
                b'!' | b'?'..=b'~' => {
                    let (count, value) = if command == b'!' {
                        let count = usize::from(self.number()).max(1);
                        let (&value, rest) = self.data.split_first()?;
                        self.data = rest;
                        (count, value)
                    } else {
                        (1, command)
                    };
                    if !(b'?'..=b'~').contains(&value) {
                        return None;
                    }
                    let end = self.x.checked_add(count)?;
                    let lower = self.y.checked_add(6)?;
                    self.work = self.work.checked_add(count * 6)?;
                    if end > MAX_SIDE || lower > MAX_SIDE || self.work > MAX_PIXELS * 8 {
                        return None;
                    }
                    band(
                        self.x,
                        self.y,
                        count,
                        value - b'?',
                        self.palette[self.selected],
                    );
                    self.x = end;
                    self.size[0] = self.size[0].max(end);
                    let ink = u8::BITS - (value - b'?').leading_zeros();
                    self.size[1] = self.size[1].max(self.y + usize::try_from(ink.max(1)).ok()?);
                }
                b'\r' | b'\n' | b'\t' | b' ' => {}
                _ => return None,
            }
            if self.y > MAX_SIDE || self.size[0] > MAX_SIDE || self.size[1] > MAX_SIDE {
                return None;
            }
        }
        Some(())
    }

    fn number(&mut self) -> u16 {
        let mut result: u16 = 0;
        while let Some((&byte, rest)) = self.data.split_first() {
            if !byte.is_ascii_digit() {
                break;
            }
            result = result
                .saturating_mul(10)
                .saturating_add(u16::from(byte - b'0'));
            self.data = rest;
        }
        result
    }

    fn params(&mut self) -> [u16; 5] {
        let mut result = [0; 5];
        for entry in &mut result {
            *entry = self.number();
            if let Some(rest) = self.data.strip_prefix(b";") {
                self.data = rest;
            } else {
                break;
            }
        }
        result
    }
}

fn hls(hue: u16, light: u16, saturation: u16) -> [u8; 4] {
    let l = f64::from(light.min(100)) / 100.;
    let s = f64::from(saturation.min(100)) / 100.;
    let h = f64::from((u32::from(hue) + 240) % 360) / 60.;
    let chroma = (1. - (2. * l - 1.).abs()) * s;
    let middle = chroma * (1. - (h % 2. - 1.).abs());
    let rgb = match h {
        h if h < 1. => [chroma, middle, 0.],
        h if h < 2. => [middle, chroma, 0.],
        h if h < 3. => [0., chroma, middle],
        h if h < 4. => [0., middle, chroma],
        h if h < 5. => [middle, 0., chroma],
        _ => [chroma, 0., middle],
    };
    let [r, g, b] = rgb.map(|channel| ((channel + l - chroma / 2.) * 255.).round() as u8);
    [r, g, b, 255]
}

pub(crate) fn decode(
    dcs: &Dcs,
    row: u64,
    column: u16,
    background: [u8; 4],
    foreground: [u8; 4],
) -> Option<SixelImage> {
    let mut bounds = Walker::new(&dcs.data, dcs.aspect, background, foreground);
    bounds.walk(|_, _, _, _, _| {})?;
    let [width, height] = bounds.size;
    if width == 0 || height == 0 || width.checked_mul(height)? > MAX_PIXELS {
        return None;
    }
    let blank = if dcs.transparent {
        [0, 0, 0, 0]
    } else {
        background
    };
    let mut pixels = vec![blank; width * height];
    let mut painter = Walker::new(&dcs.data, dcs.aspect, background, foreground);
    painter.walk(|x, y, count, bits, color| {
        for bit in 0..6 {
            if bits & (1 << bit) != 0 && y + bit < height {
                let start = (y + bit) * width + x;
                pixels[start..start + count].fill(color);
            }
        }
    })?;
    let (numerator, denominator) = bounds.aspect;
    let scaled = height.checked_mul(numerator)?.div_ceil(denominator);
    if scaled > MAX_SIDE || width.checked_mul(scaled)? > MAX_PIXELS {
        return None;
    }
    if scaled != height {
        let mut result = Vec::with_capacity(width * scaled);
        for y in 0..scaled {
            let source = y * height / scaled;
            result.extend_from_slice(&pixels[source * width..(source + 1) * width]);
        }
        pixels = result;
    }
    Some(SixelImage {
        row,
        column,
        size: [width, scaled],
        pixels: pixels.into(),
    })
}

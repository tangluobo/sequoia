//! Texture lifetime and viewport placement for inline terminal rasters.
use std::collections::VecDeque;

const PIXEL_BUDGET: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Display {
    images: VecDeque<Image>,
    pixels: usize,
    generation: u64,
    alternate: bool,
}

struct Image {
    row: u64,
    column: u16,
    size: [usize; 2],
    texture: egui::TextureHandle,
}

impl Display {
    pub(crate) fn receive(&mut self, ctx: &egui::Context, parser: &mut vt100::Parser) {
        let screen = parser.screen();
        let alt = screen.alternate_screen();
        let generation = screen.graphics_generation();
        if self.alternate != alt || self.generation != generation {
            self.images.clear();
            self.pixels = 0;
            self.alternate = alt;
            self.generation = generation;
        }
        let oldest = screen.first_retained_row();
        self.images
            .retain(|image| image.row.saturating_add(image.size[1] as u64) >= oldest);
        self.pixels = self
            .images
            .iter()
            .map(|image| image.size[0] * image.size[1])
            .sum();
        for image in parser.take_sixel_images() {
            let pixels = image.size[0] * image.size[1];
            while self.pixels + pixels > PIXEL_BUDGET || self.images.len() >= 16 {
                let Some(oldest) = self.images.pop_front() else {
                    break;
                };
                self.pixels -= oldest.size[0] * oldest.size[1];
            }
            let colors = image
                .pixels
                .iter()
                .map(|&[r, g, b, a]| egui::Color32::from_rgba_unmultiplied(r, g, b, a))
                .collect();
            let texture = ctx.load_texture(
                "terminal-sixel",
                egui::ColorImage::new(image.size, colors),
                egui::TextureOptions::NEAREST,
            );
            self.images.push_back(Image {
                row: image.row,
                column: image.column,
                size: image.size,
                texture,
            });
            self.pixels += pixels;
        }
    }

    pub(super) fn paint(
        &self,
        painter: &egui::Painter,
        screen: &vt100::Screen,
        content: egui::Rect,
        cell: egui::Vec2,
    ) {
        if screen.alternate_screen() != self.alternate
            || screen.graphics_generation() != self.generation
        {
            return;
        }
        let first = screen.visible_row_id();
        let ppp = painter.pixels_per_point();
        for image in &self.images {
            let offset = if image.row >= first {
                (image.row - first) as f32
            } else {
                -((first - image.row) as f32)
            };
            let origin = content.min
                + egui::vec2(2. + f32::from(image.column) * cell.x, 2. + offset * cell.y);
            let origin = egui::pos2(
                (origin.x * ppp).round() / ppp,
                (origin.y * ppp).round() / ppp,
            );
            let raster = egui::Rect::from_min_size(
                origin,
                egui::vec2(image.size[0] as f32, image.size[1] as f32) / ppp,
            );
            if raster.intersects(content) {
                painter.image(
                    image.texture.id(),
                    raster,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    egui::Color32::WHITE,
                );
            }
        }
    }
}

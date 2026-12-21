use super::*;
use tomato_core::ssh_terminal::{Appearance, CLASSIC, CursorShape};
pub(super) fn screen(
    ui: &Ui,
    screen: &vt100::Screen,
    rect: egui::Rect,
    font: &egui::FontId,
    cell_size: egui::Vec2,
    view: &crate::tabs::terminal::TerminalViewState,
    cursor_visible: bool,
) {
    let egui::Vec2 {
        x: width,
        y: height,
    } = cell_size;
    let appearance = view.appearance();
    let base = rgb(appearance.palette.background);
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 0, base);
    view.graphics.paint(&painter, screen, rect, cell_size);
    let baseline = centered_baseline(&painter, font, height);
    let (rows, cols) = screen.size();
    let first_row = screen.visible_row_id();
    let range = view.selection.as_ref().map(|s| {
        if s.anchor <= s.end {
            (s.anchor, s.end)
        } else {
            (s.end, s.anchor)
        }
    });
    for row in 0..rows {
        let rendition = screen.line_rendition(row);
        let width = line_width(width, rendition);
        for col in 0..rendition.columns(cols) {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let pos =
                rect.min + egui::vec2(2. + f32::from(col) * width, 2. + f32::from(row) * height);
            let cell_rect = egui::Rect::from_min_size(
                pos,
                egui::vec2(width * if cell.is_wide() { 2.0 } else { 1.0 }, height),
            );
            if !cell_rect.intersects(rect) {
                continue;
            }
            let (mut fg, mut bg) = (
                foreground(cell.fgcolor(), appearance),
                background(cell.bgcolor(), appearance),
            );
            if cell.inverse() {
                std::mem::swap(&mut fg, &mut bg);
            }
            let absolute = (first_row + u64::from(row), col);
            if range.is_some_and(|(start, end)| start <= absolute && absolute <= end) {
                bg = rgb(appearance.palette.selection);
            }
            if bg != base {
                painter.rect_filled(cell_rect, 0, bg);
            }
            if cell.has_contents() {
                rendition_text(
                    &painter,
                    cell_rect,
                    cell.contents(),
                    font,
                    fg,
                    baseline,
                    rendition,
                );
            }
            if cell.underline() {
                painter.hline(
                    cell_rect.x_range(),
                    cell_rect.bottom() - 1.0,
                    egui::Stroke::new(1.0, fg),
                );
            }
        }
    }
    if cursor_visible && !screen.hide_cursor() && screen.scrollback() == 0 {
        let Some((cursor, cell, rendition)) = cursor_cell(screen, rect.min, cell_size) else {
            return;
        };
        let fill = appearance
            .cursor_color
            .map(rgb)
            .unwrap_or_else(|| foreground(cell.fgcolor(), appearance));
        if appearance.cursor_shape != CursorShape::Block {
            let stroke = if appearance.cursor_shape == CursorShape::Bar {
                egui::Rect::from_min_size(cursor.min, egui::vec2(2., cursor.height()))
            } else {
                egui::Rect::from_min_max(
                    egui::pos2(cursor.left(), cursor.bottom() - 2.),
                    cursor.max,
                )
            };
            painter.rect_filled(stroke, 0, fill);
            return;
        }
        let text_color = background(cell.bgcolor(), appearance);
        let (fill, text_color) = if fill == text_color {
            if appearance.cursor_color.is_none() {
                (Color32::WHITE, Color32::BLACK)
            } else if fill.intensity() > 0.5 {
                (fill, Color32::BLACK)
            } else {
                (fill, Color32::WHITE)
            }
        } else {
            (fill, text_color)
        };
        painter.rect_filled(cursor, 0, fill);
        if cell.has_contents() {
            rendition_text(
                &painter,
                cursor,
                cell.contents(),
                font,
                text_color,
                baseline,
                rendition,
            );
        }
    }
}

pub(super) fn cursor_cell(
    screen: &vt100::Screen,
    origin: egui::Pos2,
    cell_size: egui::Vec2,
) -> Option<(egui::Rect, &vt100::Cell, vt100::LineRendition)> {
    let (row, col) = screen.cursor_position();
    let rendition = screen.line_rendition(row);
    let columns = rendition.columns(screen.size().1);
    // Pending autowrap is one logical column past the visible grid.
    let mut col = col.min(columns.saturating_sub(1));
    let mut cell = screen.cell(row, col)?;
    if col > 0 && cell.is_wide_continuation() {
        col -= 1;
        cell = screen.cell(row, col)?;
    }
    let width = line_width(cell_size.x, rendition);
    let height = cell_size.y;
    let cursor = egui::Rect::from_min_size(
        origin + egui::vec2(2. + f32::from(col) * width, 2. + f32::from(row) * height),
        egui::vec2(width * if cell.is_wide() { 2. } else { 1. }, height),
    );
    Some((cursor, cell, rendition))
}

pub(super) fn line_width(width: f32, rendition: vt100::LineRendition) -> f32 {
    if rendition == vt100::LineRendition::Normal {
        width
    } else {
        width * 2.
    }
}

fn rendition_text(
    painter: &egui::Painter,
    bounds: egui::Rect,
    contents: String,
    font: &egui::FontId,
    color: Color32,
    baseline: f32,
    rendition: vt100::LineRendition,
) {
    use vt100::LineRendition::*;
    match rendition {
        Normal => text(painter, bounds.min, contents, font, color, baseline),
        DoubleHeightTop | DoubleHeightBottom => {
            let font = egui::FontId::new(font.size * 2., font.family.clone());
            let origin = if rendition == DoubleHeightTop {
                bounds.min
            } else {
                bounds.min - egui::vec2(0., bounds.height())
            };
            let row = egui::Rect::from_min_max(
                egui::pos2(painter.clip_rect().left(), bounds.top()),
                egui::pos2(painter.clip_rect().right(), bounds.bottom()),
            );
            let painter = painter.with_clip_rect(painter.clip_rect().intersect(row));
            text(&painter, origin, contents, &font, color, baseline * 2.);
        }
        DoubleWidth => {
            let mut galley = layout(painter, contents, font, color);
            let wide = std::sync::Arc::make_mut(&mut galley);
            let stretch = |rect: &mut egui::Rect| {
                rect.min.x *= 2.;
                rect.max.x *= 2.;
            };
            stretch(&mut wide.rect);
            stretch(&mut wide.mesh_bounds);
            for placed in &mut wide.rows {
                placed.pos.x *= 2.;
                let row = std::sync::Arc::make_mut(&mut placed.row);
                row.size.x *= 2.;
                stretch(&mut row.visuals.mesh_bounds);
                for vertex in &mut row.visuals.mesh.vertices {
                    vertex.pos.x *= 2.;
                }
            }
            painter.galley(text_origin(bounds.min, &galley, baseline), galley, color);
        }
    }
}
/// A separate galley per terminal cell must still use the same baseline.
/// Aligning every fallback face's top puts CJK and Latin at different heights.
fn text(
    painter: &egui::Painter,
    pos: egui::Pos2,
    contents: String,
    font: &egui::FontId,
    color: Color32,
    baseline: f32,
) {
    let galley = layout(painter, contents, font, color);
    painter.galley(text_origin(pos, &galley, baseline), galley, color);
}

fn layout(
    painter: &egui::Painter,
    contents: String,
    font: &egui::FontId,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(contents, font.clone(), color, f32::INFINITY);
    job.align_on_baseline = true;
    painter.layout_job(job)
}

fn first_baseline(galley: &egui::Galley) -> Option<f32> {
    galley
        .rows
        .first()
        .and_then(|row| row.glyphs.first().map(|glyph| row.pos.y + glyph.pos.y))
}

fn centered_baseline(painter: &egui::Painter, font: &egui::FontId, height: f32) -> f32 {
    // Center capitals and digits using their ink, then share the baseline across the grid.
    let sample = layout(painter, "H0".into(), font, rgb(CLASSIC.foreground));
    let bounds = if sample.mesh_bounds.is_positive() {
        sample.mesh_bounds
    } else {
        sample.rect
    };
    height * 0.5 + first_baseline(&sample).unwrap_or(bounds.center().y) - bounds.center().y
}

fn text_origin(pos: egui::Pos2, galley: &egui::Galley, baseline: f32) -> egui::Pos2 {
    pos + egui::vec2(0., baseline - first_baseline(galley).unwrap_or(baseline))
}

pub(super) fn composition(
    painter: &egui::Painter,
    cursor: egui::Rect,
    contents: &str,
    font: &egui::FontId,
    appearance: &Appearance,
) {
    let fg = rgb(appearance.palette.foreground);
    let galley = layout(painter, contents.to_owned(), font, fg);
    let bounds =
        egui::Rect::from_min_size(cursor.min, egui::vec2(galley.size().x, cursor.height()));
    painter.rect_filled(bounds, 0, rgb(appearance.palette.background));
    let baseline = centered_baseline(painter, font, cursor.height());
    painter.galley(text_origin(cursor.min, &galley, baseline), galley, fg);
    painter.hline(
        bounds.x_range(),
        bounds.bottom() - 1.,
        egui::Stroke::new(1., fg),
    );
}
fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}
fn foreground(value: vt100::Color, appearance: &Appearance) -> Color32 {
    color(value, appearance.palette.foreground, appearance)
}
fn background(value: vt100::Color, appearance: &Appearance) -> Color32 {
    let palette = &appearance.palette;
    // Preserve the original terminal's dark background for ANSI black until its palette is customized.
    let value = if matches!(value, vt100::Color::Idx(0))
        && palette.background == CLASSIC.background
        && palette.ansi[0] == CLASSIC.ansi[0]
    {
        vt100::Color::Default
    } else {
        value
    };
    color(value, palette.background, appearance)
}
fn color(color: vt100::Color, default: [u8; 3], appearance: &Appearance) -> Color32 {
    if !appearance.ansi_colors {
        return rgb(default);
    }
    match color {
        vt100::Color::Default => rgb(default),
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        vt100::Color::Idx(index) => {
            let [r, g, b] = if index < 16 {
                appearance.palette.ansi[usize::from(index)]
            } else if index >= 232 {
                let gray = 8 + (index - 232) * 10;
                [gray, gray, gray]
            } else {
                let value = index - 16;
                let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
                [level(value / 36), level((value / 6) % 6), level(value % 6)]
            };
            Color32::from_rgb(r, g, b)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FG: Color32 = Color32::from_rgb(229, 229, 229);
    const BG: Color32 = Color32::from_rgb(30, 30, 30);

    #[test]
    fn ssh_palette_colors_follow_session_configuration() {
        let mut appearance = Appearance::default();
        assert_eq!(background(vt100::Color::Idx(0), &appearance), BG);
        appearance.palette.background = [250, 250, 250];
        appearance.palette.ansi[0] = [10, 20, 30];
        appearance.palette.ansi[1] = [40, 50, 60];
        assert_eq!(
            background(vt100::Color::Idx(0), &appearance),
            rgb([10, 20, 30])
        );
        assert_eq!(
            foreground(vt100::Color::Idx(1), &appearance),
            rgb([40, 50, 60])
        );
        assert_eq!(
            foreground(vt100::Color::Rgb(2, 3, 4), &appearance),
            rgb([2, 3, 4])
        );
        appearance.ansi_colors = false;
        assert_eq!(foreground(vt100::Color::Idx(1), &appearance), FG);
        assert_eq!(
            background(vt100::Color::Rgb(2, 3, 4), &appearance),
            rgb([250, 250, 250])
        );
    }

    #[cfg(windows)]
    #[test]
    fn mixed_cjk_pid_combining_marks_and_cursor_share_a_baseline_at_each_dpi() -> anyhow::Result<()>
    {
        for dpi in [1., 1.25, 1.5, 2.] {
            for lcd in [false, true] {
                let context = egui::Context::default();
                let mut fonts = egui::FontDefinitions::default();
                let mono =
                    egui::FontData::from_owned(std::fs::read("C:/Windows/Fonts/consola.ttf")?);
                let mut cjk =
                    egui::FontData::from_owned(std::fs::read("C:/Windows/Fonts/msyh.ttc")?);
                cjk.index = 1;
                fonts.font_data.insert("terminal-mono".into(), mono.into());
                fonts.font_data.insert("terminal-cjk".into(), cjk.into());
                fonts.families.insert(
                    egui::FontFamily::Monospace,
                    vec!["terminal-mono".into(), "terminal-cjk".into()],
                );
                crate::font_assets::install(&context, fonts);
                context.set_theme(egui::Theme::Light);
                context.style_mut_of(egui::Theme::Light, |style| {
                    style.visuals.text_options.lcd_subpixel = lcd
                });
                let mut parser = vt100::Parser::new(2, 100, 0);
                parser.process("[INFO] 终止进程 PID: 2107207 e\u{301}\r".as_bytes());
                let mut input = egui::RawInput::default();
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(dpi);
                let mut row_center = 0.;
                let mut output = context.run_ui(input, |ui| {
                    let font = egui::FontId::monospace(13.);
                    row_center = ui.max_rect().min.y + 2. + 9.;
                    let width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, 'M'));
                    screen(
                        ui,
                        parser.screen(),
                        ui.max_rect(),
                        &font,
                        egui::vec2(width, 18.),
                        &Default::default(),
                        true,
                    );
                });
                let mut baselines = Vec::new();
                let mut fallback = false;
                let mut digit_center = None;
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        fallback |= text.galley.job.text.contains('进');
                        if text.galley.job.text == "0" {
                            digit_center = Some(text.visual_bounding_rect().center().y);
                        }
                        for row in &text.galley.rows {
                            for glyph in &row.glyphs {
                                baselines.push(text.pos.y + row.pos.y + glyph.pos.y);
                            }
                        }
                    }
                }
                assert!(fallback && baselines.len() > 25);
                assert!(
                    baselines.iter().all(|y| (y - baselines[0]).abs() < 0.001),
                    "DPI {dpi}, LCD {lcd}: {baselines:?}"
                );
                assert!((digit_center.unwrap() - row_center).abs() <= 1. / dpi);
                output.textures_delta.clear();
            }
        }
        Ok(())
    }
    fn frame(screen: &vt100::Screen, visible: bool) -> egui::FullOutput {
        let context = egui::Context::default();
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(200., 100.),
                )),
                ..Default::default()
            },
            |ui| {
                super::screen(
                    ui,
                    screen,
                    ui.max_rect(),
                    &egui::FontId::monospace(13.),
                    egui::vec2(8., 18.),
                    &Default::default(),
                    visible,
                );
            },
        );
        output.textures_delta.clear();
        output
    }
    fn block(output: &egui::FullOutput, fill: Color32) -> Option<egui::Rect> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == fill => Some(rect.rect),
            _ => None,
        })
    }
    #[test]
    fn reverse_header_and_shell_prompt_use_the_terminal_grid() {
        let lines = [
            "USER PR NI  VIRT   RES",
            "root 20  0 25604 13128",
            "root@host:~# ",
        ];
        let mut parser = vt100::Parser::new(3, 24, 0);
        parser.process(
            format!("\x1b[7m{}\x1b[0m\r\n{}\r\n{}", lines[0], lines[1], lines[2]).as_bytes(),
        );
        let output = frame(parser.screen(), true);
        let mut text = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if !text.galley.job.text.trim().is_empty() => Some(text),
            _ => None,
        });
        let mut row_baseline = None;
        for (row, line) in lines.iter().enumerate() {
            for (col, character) in line.char_indices().filter(|(_, ch)| *ch != ' ') {
                let shape = text.next().expect("missing character");
                assert_eq!(shape.galley.job.text, character.to_string());
                assert_eq!(shape.pos.x, 2. + col as f32 * 8.);
                let placed = &shape.galley.rows[0];
                let top = 2. + row as f32 * 18.;
                let baseline = shape.pos.y + placed.pos.y + placed.glyphs[0].pos.y - top;
                assert!((baseline - *row_baseline.get_or_insert(baseline)).abs() < 0.001);
                if character == '0' {
                    assert!((shape.visual_bounding_rect().center().y - (top + 9.)).abs() <= 1.);
                }
            }
        }
        assert!(text.next().is_none());
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Rect(r) if r.fill == FG && r.rect == egui::Rect::from_min_size(
                egui::pos2(2. + lines[2].len() as f32 * 8., 2. + 2. * 18.),
                egui::vec2(8., 18.),
            )
        )));
    }
    #[test]
    fn blinking_block_disappears_without_erasing_the_underlying_character() {
        let mut parser = vt100::Parser::new(2, 8, 20);
        parser.process(b"A\r");
        let on = frame(parser.screen(), true);
        assert_eq!(
            block(&on, FG),
            Some(egui::Rect::from_min_size(
                egui::pos2(2., 2.),
                egui::vec2(8., 18.)
            ))
        );
        assert!(on.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "A" && text.fallback_color == BG)));
        let off = frame(parser.screen(), false);
        assert!(block(&off, FG).is_none());
        assert!(off.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "A" && text.fallback_color == FG)));
    }
    #[test]
    fn prompt_at_right_edge_keeps_its_cursor_until_next_character_wraps() {
        let mut parser = vt100::Parser::new(3, 8, 0);
        parser.process(b"Pass: \r\nPS> pwd!");
        assert_eq!(parser.screen().cursor_position(), (1, 8));
        assert_eq!(
            block(&frame(parser.screen(), true), FG),
            Some(egui::Rect::from_min_size(
                egui::pos2(58., 20.),
                egui::vec2(8., 18.)
            ))
        );
        parser.process(b"x");
        assert_eq!(parser.screen().cursor_position(), (2, 1));
        assert_eq!(
            block(&frame(parser.screen(), true), FG),
            Some(egui::Rect::from_min_size(
                egui::pos2(10., 38.),
                egui::vec2(8., 18.)
            ))
        );
    }
    #[test]
    fn remote_hidden_cursor_and_scrollback_do_not_paint_a_block() {
        let mut parser = vt100::Parser::new(2, 8, 20);
        parser.process(b"A\x1b[?25l");
        assert!(block(&frame(parser.screen(), true), FG).is_none());
        parser.process(b"\x1b[?25h\r\nb\r\nc");
        parser.set_scrollback(1);
        assert!(parser.screen().scrollback() > 0);
        assert!(block(&frame(parser.screen(), true), FG).is_none());
    }
    #[test]
    fn scrollback_beyond_one_screen_paints_only_the_visible_history() {
        let mut parser = vt100::Parser::new(3, 16, 40);
        let output = (1..=20)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\r\n");
        parser.process(output.as_bytes());
        for (offset, expected) in [
            (0, ["line 18", "line 19", "line 20"]),
            (2, ["line 16", "line 17", "line 18"]),
            (3, ["line 15", "line 16", "line 17"]),
            (10, ["line 8", "line 9", "line 10"]),
            (usize::MAX, ["line 1", "line 2", "line 3"]),
            (0, ["line 18", "line 19", "line 20"]),
        ] {
            parser.set_scrollback(offset);
            let screen = parser.screen();
            assert_eq!(screen.rows(0, 16).collect::<Vec<_>>(), expected);
            assert!(screen.cell(3, 0).is_none());
            assert_eq!(block(&frame(screen, true), FG).is_some(), offset == 0);
        }
    }
    #[test]
    fn cursor_uses_the_whole_wide_character_and_legacy_attribute_colors() {
        let mut parser = vt100::Parser::new(2, 8, 0);
        parser.process("\x1b[31;44m中\x1b[1;2H".as_bytes());
        assert_eq!(
            block(&frame(parser.screen(), true), Color32::from_rgb(205, 0, 0)),
            Some(egui::Rect::from_min_size(
                egui::pos2(2., 2.),
                egui::vec2(16., 18.)
            ))
        );
        let mut parser = vt100::Parser::new(2, 8, 0);
        parser.process(b"\x1b[31;41mA\r");
        assert!(block(&frame(parser.screen(), true), Color32::WHITE).is_some());
    }
}

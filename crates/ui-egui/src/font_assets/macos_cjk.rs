use egui::{FontData, FontDefinitions, FontFamily};

const FACE: &str = "noto-sans-sc-fallback";

pub(crate) fn add_fallback(fonts: &mut FontDefinitions) {
    // PingFang can be absent from the system font directory on macOS 15 and later.
    // Keep the original font order for glyphs the current fonts can render.
    fonts.font_data.insert(
        FACE.into(),
        FontData::from_static(include_bytes!("../../assets/fonts/NotoSansSC-Regular.otf")).into(),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push(FACE.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, FontId};

    #[test]
    fn macos_fallback_renders_chinese_table_and_editor_text_without_system_fonts() {
        let mut definitions = FontDefinitions::default();
        let table = FontFamily::Name("table".into());
        let original = definitions.families.clone();
        add_fallback(&mut definitions);
        let proportional = &definitions.families[&FontFamily::Proportional];
        assert_eq!(proportional.last().map(String::as_str), Some(FACE));
        assert!(proportional.starts_with(&original[&FontFamily::Proportional]));
        definitions
            .families
            .insert(table.clone(), proportional.clone());

        let ctx = Context::default();
        ctx.set_fonts(definitions);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.fonts_mut(|fonts| {
                for family in [
                    FontFamily::Proportional,
                    FontFamily::Monospace,
                    table.clone(),
                ] {
                    assert!(fonts.has_glyphs(&FontId::new(13., family), "数据库・订单编号繁體"));
                }
            });
        });
        output.textures_delta.clear();
    }
}

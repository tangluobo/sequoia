use super::{CdrReport, directory::Files};
use crate::backup::Control;
use anyhow::{Context as _, Result, ensure};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read as _, Seek as _, Write as _},
    path::Path,
    sync::Once,
};
use tracedraw_core::{Document, Shape, ShapeKind};

const MIB: u64 = 1024 * 1024;
const MAX_DETAILS: usize = 8;

pub(super) fn batch(source: &Path, destination: &Path, control: &Control) -> Result<CdrReport> {
    let mut report = CdrReport::default();
    let source_is_directory = source.is_dir();
    let mut convert = |path: &Path| -> Result<()> {
        control.check()?;
        let relative = if source_is_directory {
            path.strip_prefix(source)?
        } else {
            path.file_name().context("CDR 文件名为空")?.as_ref()
        };
        report.total += 1;
        let detail = match convert_file(path, &destination.join(relative), control) {
            Ok((pages, warnings)) => {
                report.success += 1;
                report.pages += pages as u64;
                if warnings.is_empty() {
                    return Ok(());
                }
                report.warnings += 1;
                warnings.join("；")
            }
            Err(error) if !control.cancelled() => {
                report.failed += 1;
                format!("转换失败：{error:#}")
            }
            Err(error) => return Err(error),
        };
        if report.details.len() < MAX_DETAILS {
            report.details.push(
                format!("{}：{detail}", relative.display())
                    .chars()
                    .take(240)
                    .collect(),
            );
        }
        Ok(())
    };
    if source_is_directory {
        let mut files = Files::new(source, "cdr")?;
        while let Some(path) = files.next(control)? {
            convert(&path)?;
        }
    } else {
        ensure!(
            source.is_file()
                && source
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("cdr")),
            "请选择 CDR 文件或包含 CDR 文件的目录"
        );
        convert(source)?;
    }
    ensure!(report.total > 0, "未找到 CDR 文件");
    Ok(report)
}

fn convert_file(source: &Path, output: &Path, control: &Control) -> Result<(usize, Vec<String>)> {
    let reader = checked_reader(source, control)?;
    let title = source.file_stem().unwrap_or_default().to_string_lossy();
    static CODEC: Once = Once::new();
    CODEC.call_once(|| {
        tracedraw_cdr::set_open_ram(512 * MIB);
        tracedraw_text::install();
    });
    let (document, parsed) =
        tracedraw_cdr::open_reader(reader, &title, || control.check().map_err(io::Error::other))
            .context("无法读取 CDR")?;
    control.check()?;
    let pages = document.pages.len();
    ensure!(pages > 0, "CDR 不包含页面");
    ensure!(pages <= 128, "CDR 超过 128 页");
    let mut warnings = Vec::new();
    if parsed.skipped_objects > 0 {
        warnings.push(format!("无法读取 {} 个 CDR 对象", parsed.skipped_objects));
    }
    if parsed.bitmap_effects_omitted {
        warnings.push("部分位图效果无法读取".into());
    }
    let shapes = || document.all_layers().flat_map(|layer| &layer.shapes);
    if shapes().any(omits_raster_content)
        || document
            .symbols
            .iter()
            .any(|symbol| omits_raster_content(&symbol.shape))
    {
        warnings.push("AI 导出省略了位图或光栅效果".into());
    }
    if !document.fonts.is_empty() {
        warnings.push("内嵌字体按本机字体替代".into());
    }
    if let Some(warning) = parsed.warnings.first() {
        warnings.push(format!(
            "CDR 读取提示（{} 条）：{warning}",
            parsed.warnings.len()
        ));
    }

    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).context("无法创建输出目录")?;
    if pages == 1 {
        let target = output.with_extension("ai");
        let mut temporary = tempfile::Builder::new()
            .prefix(".tomato-convert-")
            .tempfile_in(parent)?;
        let painted = write_page(&document, 0, temporary.as_file_mut(), control)?;
        ensure!(
            painted || parsed.skipped_objects == 0 && !page_has_art(&document, 0),
            "该页没有可导出的矢量图形"
        );
        control.check()?;
        temporary
            .persist_noclobber(&target)
            .map_err(|e| e.error)
            .with_context(|| format!("无法保存 {}（已有文件会保留）", target.display()))?;
    } else {
        let target = output.with_extension("ai-pages");
        ensure!(
            !target.try_exists()?,
            "输出目录已存在：{}",
            target.display()
        );
        let staging = tempfile::Builder::new()
            .prefix(".tomato-convert-")
            .tempdir_in(parent)?;
        let mut blank_pages = 0;
        let mut exported_art = false;
        for index in 0..pages {
            let mut file = File::create(staging.path().join(format!("page-{:03}.ai", index + 1)))?;
            if write_page(&document, index, &mut file, control)? {
                exported_art = true;
            } else if page_has_art(&document, index) {
                blank_pages += 1;
            }
        }
        ensure!(
            exported_art || blank_pages == 0 && parsed.skipped_objects == 0,
            "CDR 没有可导出的矢量图形"
        );
        if blank_pages > 0 {
            warnings.push(format!("{blank_pages} 页内容未能导出，保留了空白页面"));
        }
        control.check()?;
        ensure!(
            !target.try_exists()?,
            "输出目录已存在：{}",
            target.display()
        );
        fs::rename(staging.path(), &target)
            .with_context(|| format!("无法保存 {}", target.display()))?;
        let _ = staging.keep();
    }
    Ok((pages, warnings))
}

fn checked_reader(path: &Path, control: &Control) -> Result<BufReader<File>> {
    let mut reader = BufReader::new(File::open(path).context("无法打开 CDR 文件")?);
    ensure!(
        reader.get_ref().metadata()?.len() <= 128 * MIB,
        "CDR 文件超过 128 MiB"
    );
    let mut magic = [0; 4];
    reader.read_exact(&mut magic).context("CDR 文件不完整")?;
    reader.rewind()?;
    if &magic == b"PK\x03\x04" {
        let mut archive = zip::ZipArchive::new(&mut reader).context("CDR 压缩容器损坏")?;
        let mut expanded = 0u64;
        for index in 0..archive.len() {
            control.check()?;
            expanded = expanded.saturating_add(archive.by_index_raw(index)?.size());
            ensure!(expanded <= 512 * MIB, "CDR 压缩容器展开后超过 512 MiB");
        }
    }
    reader.rewind()?;
    Ok(reader)
}

fn omits_raster_content(shape: &Shape) -> bool {
    if !shape.visible {
        return false;
    }
    if shape
        .raster_fx
        .as_ref()
        .is_some_and(|stack| stack.effects.iter().any(|effect| effect.visible))
    {
        return true;
    }
    match &shape.kind {
        ShapeKind::Bitmap { .. } => true,
        ShapeKind::Group { children } => children.iter().any(omits_raster_content),
        ShapeKind::ClipFrame { frame, contents } => {
            omits_raster_content(frame) || contents.iter().any(omits_raster_content)
        }
        _ => false,
    }
}

fn page_has_art(document: &Document, index: usize) -> bool {
    let page = &document.pages[index];
    page.background.is_some()
        || document.layers_for_page(page.id).is_ok_and(|layers| {
            layers.iter().any(|layer| {
                layer.visible && layer.printable && layer.shapes.iter().any(|shape| shape.visible)
            })
        })
}

// Illustrator 8 emits these standalone operators when a path paints artwork.
fn write_page(
    document: &Document,
    index: usize,
    file: &mut File,
    control: &Control,
) -> Result<bool> {
    control.check()?;
    let ai = tracedraw_io::ai::page_to_ai8(document, index);
    ensure!(ai.len() as u64 <= 64 * MIB, "单页 AI 文件超过 64 MiB");
    control.check()?;
    let painted = ai
        .lines()
        .any(|line| matches!(line, "f" | "F" | "s" | "S" | "b" | "B"));
    file.write_all(ai.as_bytes()).context("无法写入 AI")?;
    file.sync_all()?;
    Ok(painted)
}

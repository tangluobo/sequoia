use super::*;
use std::{fs, io::Write as _, path::Path};
use windows::Win32::System::SystemServices::{SFGAO_FOLDER, SFGAO_LINK, SFGAO_STREAM};

pub(super) fn stage(items: &IShellItemArray) -> Result<tempfile::TempDir> {
    let temporary = new_directory()?;
    let error = match shell_copy(items, temporary.path()) {
        Ok(()) => return Ok(temporary),
        Err(error) => error,
    };
    drop(temporary);
    let temporary = new_directory()?;
    stream_items(items, temporary.path())
        .with_context(|| format!("Windows 复制失败（{error:#}），直接读取压缩包也失败"))?;
    Ok(temporary)
}

fn new_directory() -> Result<tempfile::TempDir> {
    Ok(tempfile::Builder::new().prefix("tomato-drop-").tempdir()?)
}

fn shell_copy(items: &IShellItemArray, directory: &Path) -> Result<()> {
    let path: Vec<_> = directory.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let destination: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        operation.SetOperationFlags(
            FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NOCONFIRMMKDIR,
        )?;
        operation.CopyItems(items, &destination)?;
        let copied = operation.PerformOperations();
        let aborted = operation.GetAnyOperationsAborted();
        copied?;
        ensure!(!aborted?.as_bool(), "Windows 中止了文件复制");
    }
    ensure!(
        fs::read_dir(directory)?.next().is_some(),
        "Windows 未解出文件"
    );
    Ok(())
}

pub(super) fn stream_items(items: &IShellItemArray, directory: &Path) -> Result<()> {
    let mut remaining = 100_000;
    let mut buffer = vec![0; 64 * 1024];
    for index in 0..unsafe { items.GetCount()? } {
        let item = unsafe { items.GetItemAt(index)? };
        stream_item(&item, directory, 0, &mut remaining, &mut buffer)?;
    }
    Ok(())
}

fn stream_item(
    item: &IShellItem,
    directory: &Path,
    depth: usize,
    remaining: &mut usize,
    buffer: &mut [u8],
) -> Result<()> {
    ensure!(
        depth <= 64 && *remaining > 0,
        "压缩包目录超过深度或条目限制"
    );
    *remaining -= 1;
    let pointer = unsafe { item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)? };
    let name = unsafe { pointer.to_string() };
    unsafe { CoTaskMemFree(Some(pointer.0.cast())) };
    let name = name?;
    ensure!(valid_name(&name), "不支持的压缩包条目名称：{name}");
    let path = directory.join(&name);
    let attributes = unsafe { item.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM | SFGAO_LINK)? };
    ensure!(!attributes.contains(SFGAO_LINK), "不跟随快捷方式：{name}");
    if attributes.contains(SFGAO_FOLDER) && !attributes.contains(SFGAO_STREAM) {
        fs::create_dir(&path)?;
        let children: IEnumShellItems =
            unsafe { item.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems)? };
        loop {
            let mut child = [None];
            unsafe { children.Next(&mut child, None)? };
            let Some(child) = child[0].take() else {
                break;
            };
            stream_item(&child, &path, depth + 1, remaining, buffer)?;
        }
    } else {
        let stream: IStream = unsafe { item.BindToHandler(None::<&IBindCtx>, &BHID_Stream) }
            .with_context(|| format!("无法打开：{name}"))?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        loop {
            let mut count = 0;
            unsafe {
                stream
                    .Read(
                        buffer.as_mut_ptr().cast(),
                        buffer.len() as u32,
                        Some(&mut count),
                    )
                    .ok()?
            };
            if count == 0 {
                break;
            }
            let chunk = buffer
                .get(..count as usize)
                .context("读取的文件块大小无效")?;
            output.write_all(chunk)?;
        }
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|ch| ch.is_control() || r#"/\:<>"|?*"#.contains(ch))
    {
        return false;
    }
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

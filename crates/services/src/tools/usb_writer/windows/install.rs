use super::*;
use crate::backup::Control;
use anyhow::{Context, ensure};
use std::{
    fs::File,
    io::{Read, Write},
    process::Command,
};

const FAT32_MAX: u64 = u32::MAX as u64;
const PARTITION_MAX: u64 = 30 * 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;

#[derive(Default)]
struct Plan {
    files: Vec<PathBuf>,
    directories: Vec<PathBuf>,
    bytes: u64,
    split_wim: Option<PathBuf>,
}

pub(super) fn write(disk: &Disk, image: &Path, control: &Control) -> Result<String> {
    ensure!(
        image
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case("iso")),
        "Windows UEFI 模式需要 Windows 安装 ISO"
    );
    let mounted = storage::Mounted::open(image)?;
    let plan = plan(&mounted.root, control)?;
    let usable = disk.size.saturating_sub(4 * MIB).min(PARTITION_MAX) / MIB * MIB;
    let cluster_slack = plan.files.len() as u64 * 32 * 1024;
    ensure!(
        usable
            >= plan
                .bytes
                .saturating_add(cluster_slack)
                .saturating_add(64 * MIB),
        "U 盘的 FAT32 安装分区容量不足"
    );
    let dism = storage::system_dir()?.join("dism.exe");
    if plan.split_wim.is_some() {
        ensure!(
            dism.is_file(),
            "当前 Windows 缺少 DISM，无法拆分 install.wim"
        );
    }
    control.check()?;
    control.log("正在重建 U 盘分区并格式化 FAT32…");
    let destination = storage::format(disk, image, usable)?;
    let volume = raw::volume_device(destination.to_str().context("卷路径无效")?, disk)?;
    control.check()?;
    control.log("正在写入 Windows 安装文件…");
    copy(&mounted.root, &destination, &plan, control)?;
    if let Some(wim) = &plan.split_wim {
        control.check()?;
        volume.check_disk(disk.number)?;
        control.log("正在将超出 FAT32 限制的 install.wim 拆分为 SWM…");
        let output = destination.join(r"sources\install.swm");
        let status = storage::hidden(&mut Command::new(dism))
            .args(["/English", "/Split-Image"])
            .arg(format!("/ImageFile:{}", mounted.root.join(wim).display()))
            .arg(format!("/SWMFile:{}", output.display()))
            .arg("/FileSize:3800")
            .output()
            .context("无法启动 Windows DISM")?
            .status;
        ensure!(
            status.success() && output.is_file(),
            "DISM 拆分 install.wim 失败（{status}）"
        );
    }
    volume.sync_all().context("无法刷新 U 盘上的安装文件")?;
    control.check()?;
    Ok("Windows UEFI 启动盘制作完成".into())
}

fn plan(root: &Path, control: &Control) -> Result<Plan> {
    ensure!(
        root.join(r"sources\boot.wim").is_file()
            && ["install.wim", "install.esd", "install.swm"]
                .iter()
                .any(|file| root.join("sources").join(file).is_file())
            && ["bootx64.efi", "bootaa64.efi", "bootia32.efi"]
                .iter()
                .any(|file| root.join(r"efi\boot").join(file).is_file()),
        "ISO 缺少 Windows 安装文件或可移动设备的 UEFI 启动文件"
    );
    let mut plan = Plan::default();
    let mut pending = vec![PathBuf::new()];
    while let Some(directory) = pending.pop() {
        control.check()?;
        for entry in fs::read_dir(root.join(&directory))? {
            let entry = entry?;
            let relative = directory.join(entry.file_name());
            let kind = entry.file_type()?;
            ensure!(
                plan.files.len() + plan.directories.len() < 100_000,
                "镜像中的文件数量过多"
            );
            if kind.is_dir() {
                pending.push(relative.clone());
                plan.directories.push(relative);
            } else {
                ensure!(kind.is_file(), "镜像包含不支持的文件类型");
                let size = entry.metadata()?.len();
                plan.bytes = plan.bytes.checked_add(size).context("镜像内容过大")?;
                if size > FAT32_MAX {
                    ensure!(
                        relative
                            .to_string_lossy()
                            .eq_ignore_ascii_case(r"sources\install.wim"),
                        "文件 {} 超出 FAT32 的单文件大小限制",
                        relative.display()
                    );
                    plan.split_wim = Some(relative);
                } else {
                    plan.files.push(relative);
                }
            }
        }
    }
    Ok(plan)
}

fn copy(source: &Path, destination: &Path, plan: &Plan, control: &Control) -> Result<()> {
    control.start(plan.bytes);
    for directory in &plan.directories {
        control.check()?;
        fs::create_dir(destination.join(directory))?;
    }
    let mut buffer = vec![0; MIB as usize];
    let mut written = 0;
    for file in &plan.files {
        control.check()?;
        let mut input = File::open(source.join(file))?;
        let mut output = File::create_new(destination.join(file))?;
        loop {
            control.check()?;
            let size = input.read(&mut buffer)?;
            if size == 0 {
                break;
            }
            output
                .write_all(&buffer[..size])
                .with_context(|| format!("无法写入 {}", file.display()))?;
            written += size as u64;
            control.records(written);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_and_copies_a_windows_installation_tree_without_a_device() -> Result<()> {
        let source = tempfile::tempdir()?;
        let target = tempfile::tempdir()?;
        for file in [
            r"sources\boot.wim",
            r"sources\install.esd",
            r"efi\boot\bootx64.efi",
            r"安装说明.txt",
        ] {
            let path = source.path().join(file);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, b"fixture")?;
        }
        let control = Control::default();
        let plan = plan(source.path(), &control)?;
        assert_eq!(plan.files.len(), 4);
        copy(source.path(), target.path(), &plan, &control)?;
        assert_eq!(
            fs::read(target.path().join(r"efi\boot\bootx64.efi"))?,
            b"fixture"
        );
        assert_eq!(fs::read(target.path().join("安装说明.txt"))?, b"fixture");
        Ok(())
    }
}

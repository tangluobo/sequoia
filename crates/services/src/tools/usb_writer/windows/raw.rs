use super::*;
use crate::backup::Control;
use anyhow::{Context, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    io::{Read, Seek, Write},
    os::windows::fs::OpenOptionsExt,
};
use tomato_native_usb::{Volume, open_disk, refresh_disk};

const BLOCK: usize = 1024 * 1024;
const FILE_SHARE_READ: u32 = 1;

pub(super) fn write(disk: &Disk, image: &Path, verify: bool, control: &Control) -> Result<String> {
    let mut source = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(image)?;
    let length = source.metadata()?.len();
    ensure!(
        disk.sector_size == 512,
        "原始写入需要逻辑扇区为 512 字节的 U 盘"
    );
    ensure!(
        length > 0 && length.is_multiple_of(u64::from(disk.sector_size)),
        "镜像大小未按扇区对齐"
    );
    ensure!(length <= disk.size, "镜像大于 U 盘容量");
    if image
        .extension()
        .is_some_and(|value| value.eq_ignore_ascii_case("iso"))
    {
        let mut mbr = [0; 512];
        source.read_exact(&mut mbr)?;
        ensure!(
            hybrid_mbr(&mbr, length),
            "此 ISO 没有可直接写入 U 盘的分区表。Windows 安装 ISO 请使用 Windows UEFI 模式。"
        );
        source.rewind()?;
    }

    let volume_paths = storage::preflight(disk, image)?;
    control.check()?;
    let mut target = open_disk(
        Path::new(&disk.path),
        disk.number,
        disk.size,
        disk.sector_size,
    )?;
    let locked = volume_paths
        .iter()
        .map(|path| {
            let volume = volume_device(path, disk)?;
            volume.lock()?;
            Ok(volume)
        })
        .collect::<Result<Vec<_>>>()?;
    for volume in &locked {
        volume.dismount().context("无法卸载已锁定的 U 盘卷")?;
    }
    control.check()?;
    control.log("正在写入系统镜像…");
    let result = transfer(&mut source, &mut target, length, verify, control, |disk| {
        disk.sync_all()
    });
    // Flush a partial write as well, so cancellation releases the device deterministically.
    let flushed = target.sync_all();
    drop(locked);
    if let Err(error) = refresh_disk(&target) {
        control.log(&format!("Windows 未刷新分区，可重新插入 U 盘。{error}"));
    }
    result?;
    flushed?;
    Ok(if verify {
        "镜像写入和读取校验完成"
    } else {
        "镜像写入完成"
    }
    .into())
}

fn hybrid_mbr(mbr: &[u8; 512], image_size: u64) -> bool {
    mbr[510..] == [0x55, 0xaa]
        && mbr[446..510].as_chunks::<16>().0.iter().any(|entry| {
            let start = u64::from(u32::from_le_bytes(entry[8..12].try_into().unwrap()));
            let sectors = u64::from(u32::from_le_bytes(entry[12..16].try_into().unwrap()));
            matches!(entry[0], 0 | 0x80)
                && entry[4] != 0
                && sectors > 0
                && start + sectors <= image_size / 512
        })
}

fn transfer<T: Read + Write + Seek>(
    source: &mut impl Read,
    target: &mut T,
    length: u64,
    verify: bool,
    control: &Control,
    sync: impl FnOnce(&T) -> std::io::Result<()>,
) -> Result<()> {
    let mut allocation = vec![0; BLOCK + 4095];
    let skip = allocation.as_ptr().align_offset(4096);
    let buffer = &mut allocation[skip..skip + BLOCK];
    let mut expected = Sha256::new();
    control.start(length);
    let mut written = 0;
    while written < length {
        control.check()?;
        let count = (length - written).min(BLOCK as u64) as usize;
        source
            .read_exact(&mut buffer[..count])
            .context("镜像读取失败")?;
        target.write_all(&buffer[..count]).context("U 盘写入失败")?;
        if verify {
            expected.update(&buffer[..count]);
        }
        written += count as u64;
        control.records(written);
    }
    target.flush()?;
    sync(target)?;
    if verify {
        control.reset(length);
        control.log("正在从 U 盘读回校验…");
        let mut received = Sha256::new();
        target.rewind()?;
        let mut read = 0;
        while read < length {
            control.check()?;
            let count = (length - read).min(BLOCK as u64) as usize;
            target
                .read_exact(&mut buffer[..count])
                .context("U 盘读回失败")?;
            received.update(&buffer[..count]);
            read += count as u64;
            control.records(read);
        }
        ensure!(
            received.finalize() == expected.finalize(),
            "写入校验失败，U 盘上的数据与镜像不一致"
        );
    }
    Ok(())
}

pub(super) fn volume_device(path: &str, disk: &Disk) -> Result<Volume> {
    storage::volume_root(path)?;
    Volume::open(path, disk.number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    fn writes_and_verifies_an_image_in_a_temporary_file() -> Result<()> {
        let bytes = vec![0x71; BLOCK + 512];
        let mut target = tempfile::tempfile()?;
        transfer(
            &mut bytes.as_slice(),
            &mut target,
            bytes.len() as u64,
            true,
            &Control::default(),
            File::sync_all,
        )?;
        target.rewind()?;
        let mut written = Vec::new();
        target.read_to_end(&mut written)?;
        assert_eq!(written, bytes);
        Ok(())
    }

    #[test]
    fn reports_a_readback_mismatch_and_stops_before_a_cancelled_write() -> Result<()> {
        let mut target = tempfile::tempfile()?;
        let bytes = [7; 512];
        let control = Control::default();
        control.cancel();
        assert!(
            transfer(
                &mut bytes.as_slice(),
                &mut target,
                512,
                true,
                &control,
                File::sync_all
            )
            .is_err()
        );
        assert_eq!(target.metadata()?.len(), 0);
        let error = transfer(
            &mut bytes.as_slice(),
            &mut target,
            512,
            true,
            &Control::default(),
            |file| {
                let mut changed = file.try_clone()?;
                changed.rewind()?;
                changed.write_all(&[0])?;
                changed.sync_all()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("写入校验失败"));
        Ok(())
    }

    #[test]
    fn refuses_out_of_bounds_hybrid_partitions() {
        let mut header = [0; 512];
        header[510..].copy_from_slice(&[0x55, 0xaa]);
        assert!(!hybrid_mbr(&header, 1024));
        header[450] = 0x83;
        header[454..458].copy_from_slice(&1_u32.to_le_bytes());
        header[458..462].copy_from_slice(&1_u32.to_le_bytes());
        assert!(hybrid_mbr(&header, 1024));
        assert!(!hybrid_mbr(&header, 512));
    }
}

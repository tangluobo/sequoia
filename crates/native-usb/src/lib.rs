//! Windows device handles and UAC process adapters for the USB writer.
#![cfg(windows)]

use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    marker::PhantomData,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        Storage::FileSystem::{
            FILE_FLAG_WRITE_THROUGH, FILE_SHARE_READ, FILE_SHARE_WRITE,
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
        },
        System::{
            IO::DeviceIoControl,
            Ioctl::{
                DISK_GEOMETRY_EX, FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME,
                IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_UPDATE_PROPERTIES,
                IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER, VOLUME_DISK_EXTENTS,
            },
            SystemInformation::GetSystemDirectoryW,
            Threading::{
                CreateMutexW, GetCurrentProcess, OpenProcessToken, ReleaseMutex,
                WaitForSingleObject,
            },
        },
        UI::{
            Shell::{
                SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
                ShellExecuteExW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{PCWSTR, w},
};

pub const WORKER_SWITCH: &str = "--tomato-usb-worker";

pub fn system_dir() -> Result<PathBuf> {
    let mut path = [0; 260];
    // Windows writes at most the provided buffer length and reports the resulting length.
    let len = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    ensure!(len > 0 && len < path.len(), "找不到 Windows 系统目录");
    Ok(OsString::from_wide(&path[..len]).into())
}

pub struct DiskLease(OwnedHandle, PhantomData<Rc<()>>);

impl DiskLease {
    pub fn acquire(key: &str) -> Result<Self> {
        ensure!(
            !key.is_empty() && key.len() <= 64 && key.bytes().all(|b| b.is_ascii_hexdigit()),
            "刻录设备标识无效"
        );
        let name = format!(r"Global\Tomato.UsbWriter.{key}")
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        // Win32 receives a terminated name and returns an owned mutex handle on success.
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr()))? };
        let owned = unsafe { OwnedHandle::from_raw_handle(handle.0) };
        let status = unsafe { WaitForSingleObject(HANDLE(owned.as_raw_handle()), 0) };
        ensure!(
            status == WAIT_OBJECT_0 || status == WAIT_ABANDONED,
            "目标 U 盘已有刻录任务或无法锁定"
        );
        Ok(Self(owned, PhantomData))
    }
}

impl Drop for DiskLease {
    fn drop(&mut self) {
        // The marker limits this guard to the thread that acquired the mutex.
        let _ = unsafe { ReleaseMutex(HANDLE(self.0.as_raw_handle())) };
    }
}

pub fn is_elevated() -> Result<bool> {
    let mut handle = HANDLE::default();
    // The output points to valid writable storage. A successful call transfers the token handle.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle)? };
    let token = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut requested = TOKEN_ELEVATION::default();
    let mut returned = 0;
    // The handle stays open and the buffer is the size and type required by TokenElevation.
    unsafe {
        GetTokenInformation(
            HANDLE(token.as_raw_handle()),
            TokenElevation,
            Some((&raw mut requested).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )?
    };
    Ok(requested.TokenIsElevated != 0)
}

pub struct WorkerProcess(OwnedHandle);

impl WorkerProcess {
    pub fn launch(encoded: &str) -> Result<Self> {
        ensure!(
            !encoded.is_empty()
                && encoded
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "管理员刻录进程的参数无效"
        );
        let path = std::env::current_exe()?;
        let file = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let parameters = format!("{WORKER_SWITCH} {encoded}")
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let mut options = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // The strings are terminated and live until ShellExecuteExW returns. The caller owns hProcess.
        unsafe { ShellExecuteExW(&mut options) }.context("未能启用管理员权限")?;
        ensure!(!options.hProcess.is_invalid(), "Windows 未返回刻录进程句柄");
        Ok(Self(unsafe {
            OwnedHandle::from_raw_handle(options.hProcess.0)
        }))
    }

    pub fn exited(&self) -> Result<bool> {
        // Self owns a valid process handle and the zero timeout does not block.
        let status = unsafe { WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 0) };
        ensure!(
            status == WAIT_OBJECT_0 || status == WAIT_TIMEOUT,
            "无法读取刻录进程状态"
        );
        Ok(status == WAIT_OBJECT_0)
    }
}

pub fn open_disk(path: &Path, number: u32, size: u64, sector_size: u32) -> Result<File> {
    let disk = device(path).context("无法以写入模式打开目标 U 盘")?;
    let id: STORAGE_DEVICE_NUMBER = query(
        &disk,
        IOCTL_STORAGE_GET_DEVICE_NUMBER,
        size_of::<STORAGE_DEVICE_NUMBER>(),
    )?;
    let geometry: DISK_GEOMETRY_EX = query(&disk, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, 32)?;
    ensure!(
        id.DeviceNumber == number
            && id.DeviceType == 7
            && geometry.Geometry.BytesPerSector == sector_size
            && u64::try_from(geometry.DiskSize).ok() == Some(size),
        "已打开的磁盘与所选 U 盘不一致"
    );
    Ok(disk)
}

pub fn refresh_disk(file: &File) -> Result<()> {
    ioctl(file, IOCTL_DISK_UPDATE_PROPERTIES)
}

pub struct Volume(File);

impl Volume {
    pub fn open(path: &str, disk_number: u32) -> Result<Self> {
        let volume = Self(device(Path::new(path.trim_end_matches('\\')))?);
        volume.check_disk(disk_number)?;
        Ok(volume)
    }

    pub fn check_disk(&self, disk_number: u32) -> Result<()> {
        let extents: VOLUME_DISK_EXTENTS = query(
            &self.0,
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            size_of::<VOLUME_DISK_EXTENTS>(),
        )?;
        ensure!(
            extents.NumberOfDiskExtents == 1 && extents.Extents[0].DiskNumber == disk_number,
            "卷与所选 U 盘不一致"
        );
        Ok(())
    }

    pub fn lock(&self) -> Result<()> {
        ioctl(&self.0, FSCTL_LOCK_VOLUME).context("U 盘卷正在使用。请关闭占用该卷的文件后重试。")
    }

    pub fn dismount(&self) -> Result<()> {
        ioctl(&self.0, FSCTL_DISMOUNT_VOLUME)
    }

    pub fn sync_all(&self) -> std::io::Result<()> {
        self.0.sync_all()
    }
}

fn device(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_WRITE_THROUGH.0)
        .open(path)?)
}

fn ioctl(file: &File, code: u32) -> Result<()> {
    let mut returned = 0;
    // All callers use synchronous IOCTLs that require no input or output buffer.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            code,
            None,
            0,
            None,
            0,
            Some(&mut returned),
            None,
        )?
    };
    Ok(())
}

fn query<T: Default>(file: &File, code: u32, minimum: usize) -> Result<T> {
    let mut output = T::default();
    let mut returned = 0;
    // Each private call pairs the IOCTL with its repr(C) integer output structure.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            code,
            None,
            0,
            Some((&raw mut output).cast()),
            size_of::<T>() as u32,
            Some(&mut returned),
            None,
        )?
    };
    ensure!(returned as usize >= minimum, "Windows 返回的磁盘信息不完整");
    Ok(output)
}

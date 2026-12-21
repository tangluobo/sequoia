use super::*;
use anyhow::{Context, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::de::DeserializeOwned;
use std::{ffi::OsStr, os::windows::process::CommandExt, process::Command};

const COMMON: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$OutputEncoding = [Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = $OutputEncoding
function Test-Usb($disk) {
    return ([string]$disk.BusType -in @('USB','7') -and !$disk.IsBoot -and !$disk.IsSystem -and
        !$disk.IsOffline -and !$disk.IsReadOnly -and !$disk.IsClustered -and
        $disk.Size -gt 0 -and $disk.Path -and $disk.UniqueId)
}
function Confirm-Usb {
    $expected = ConvertFrom-Json -InputObject $env:TOMATO_USB_TARGET
    $disk = Get-Disk -Number ([uint32]$expected.number) -ErrorAction Stop
    if (!(Test-Usb $disk) -or [string]$disk.Path -cne $expected.path -or
        [string]$disk.UniqueId -cne $expected.uniqueId -or [string]$disk.SerialNumber -cne $expected.serial -or
        [uint64]$disk.Size -ne [uint64]$expected.size -or [uint32]$disk.LogicalSectorSize -ne $expected.sectorSize) {
        throw '目标 U 盘已改变或不可写，请刷新列表后重新选择。'
    }
    return $disk
}
function Get-UsbPartitions($disk) {
    if ($disk.NumberOfPartitions -gt 0) { Get-Partition -DiskNumber $disk.Number -ErrorAction Stop }
}
function Confirm-Source($disk) {
    $sourceVolume = Get-Volume -FilePath $env:TOMATO_USB_IMAGE -ErrorAction Stop
    if (!$sourceVolume.Path) { throw '无法识别镜像所在卷。' }
    $parts = @(Get-Partition -Volume $sourceVolume -ErrorAction Stop)
    if ($parts.Count -eq 0) { throw '无法识别镜像所在磁盘。' }
    if ($parts.DiskNumber -contains $disk.Number) { throw '镜像位于目标 U 盘，请先复制到其他磁盘。' }
}
"#;

const LIST: &str = r#"
$list = @(Get-Disk | Where-Object { Test-Usb $_ } | ForEach-Object {
    $disk = $_
    $letters = @(Get-UsbPartitions $disk | Where-Object { [int]$_.DriveLetter -ne 0 } | ForEach-Object { [string]$_.DriveLetter })
    [pscustomobject]@{ number = $disk.Number; path = [string]$disk.Path; uniqueId = [string]$disk.UniqueId;
        serial = [string]$disk.SerialNumber; name = [string]$disk.FriendlyName; size = [uint64]$disk.Size;
        sectorSize = $disk.LogicalSectorSize; letters = $letters }
})
ConvertTo-Json -InputObject $list -Compress -Depth 4
"#;

const VOLUMES: &str = r#"
$disk = Confirm-Usb
Confirm-Source $disk
$volumes = @(Get-UsbPartitions $disk | ForEach-Object {
    $_.AccessPaths | Where-Object { $_.StartsWith('\\?\Volume{', [StringComparison]::OrdinalIgnoreCase) }
    Get-Volume -Partition $_ -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Path
} | Where-Object { $_ } | Select-Object -Unique)
ConvertTo-Json -InputObject $volumes -Compress
"#;

const FORMAT: &str = r#"
$disk = Confirm-Usb
Confirm-Source $disk
if ($disk.PartitionStyle -ne 'RAW') { Clear-Disk -InputObject $disk -RemoveData -RemoveOEM -Confirm:$false }
$disk = Confirm-Usb
$disk = Initialize-Disk -InputObject $disk -PartitionStyle MBR -PassThru
$disk = Confirm-Usb
$partition = New-Partition -InputObject $disk -Size ([uint64]$env:TOMATO_USB_PARTITION_BYTES) -MbrType FAT32 -AssignDriveLetter
$volume = Format-Volume -Partition $partition -FileSystem FAT32 -NewFileSystemLabel 'TOMATO_BOOT' -Force -Confirm:$false
ConvertTo-Json -InputObject ([string]$volume.Path) -Compress
"#;

const MOUNT: &str = r#"
$path = $env:TOMATO_USB_IMAGE
$iso = Get-DiskImage -ImagePath $path
$owned = !$iso.Attached
try {
    if ($owned) { $iso = Mount-DiskImage -ImagePath $path -Access ReadOnly -PassThru }
    $volume = Get-Volume -DiskImage $iso | Select-Object -First 1
    if (!$volume.Path) { throw '镜像没有可读取的卷。' }
    ConvertTo-Json -InputObject @{ root = [string]$volume.Path; owned = $owned } -Compress
} catch {
    if ($owned) { Dismount-DiskImage -ImagePath $path -ErrorAction SilentlyContinue | Out-Null }
    throw
}
"#;

pub(super) use tomato_native_usb::system_dir;

pub(super) fn hidden(cmd: &mut Command) -> &mut Command {
    cmd.creation_flags(0x0800_0000)
}

fn powershell(
    script: &str,
    disk: Option<&Disk>,
    image: Option<&Path>,
    size: Option<u64>,
) -> Result<Vec<u8>> {
    let home = system_dir()?.join(r"WindowsPowerShell\v1.0");
    let encoded = STANDARD.encode(
        COMMON
            .encode_utf16()
            .chain(script.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let target = disk
        .map(serde_json::to_string)
        .transpose()?
        .unwrap_or_default();
    let output = hidden(&mut Command::new(home.join("powershell.exe")))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-OutputFormat",
            "Text",
            "-EncodedCommand",
            &encoded,
        ])
        .env("PSModulePath", home.join("Modules"))
        .env("TOMATO_USB_TARGET", target)
        .env(
            "TOMATO_USB_IMAGE",
            image.map_or(OsStr::new(""), Path::as_os_str),
        )
        .env("TOMATO_USB_PARTITION_BYTES", size.unwrap_or(0).to_string())
        .output()
        .context("无法调用 Windows 存储服务")?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        let reason = error
            .lines()
            .filter(|line| !line.starts_with('#'))
            .take(2)
            .collect::<Vec<_>>()
            .join(" ");
        bail!(
            "Windows 存储操作失败。{}",
            reason.chars().take(450).collect::<String>()
        );
    }
    Ok(output.stdout)
}

fn json<T: DeserializeOwned>(bytes: Vec<u8>) -> Result<T> {
    let text = std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}');
    serde_json::from_str(text).context("无法读取 Windows 存储服务返回的数据")
}

pub(super) fn disks() -> Result<Vec<Disk>> {
    json(powershell(LIST, None, None, None)?)
}

pub(super) fn preflight(disk: &Disk, image: &Path) -> Result<Vec<String>> {
    json(powershell(VOLUMES, Some(disk), Some(image), None)?)
}

pub(super) fn format(disk: &Disk, image: &Path, size: u64) -> Result<PathBuf> {
    volume_root(&json::<String>(powershell(
        FORMAT,
        Some(disk),
        Some(image),
        Some(size),
    )?)?)
}

pub(super) fn volume_root(path: &str) -> Result<PathBuf> {
    let id = path
        .strip_prefix(r"\\?\Volume{")
        .and_then(|part| part.strip_suffix(r"}\"));
    ensure!(
        id.and_then(|id| uuid::Uuid::parse_str(id).ok()).is_some(),
        "Windows 返回了无效的卷路径"
    );
    Ok(path.into())
}

pub(super) struct Mounted {
    pub root: PathBuf,
    image: Option<PathBuf>,
}

impl Mounted {
    pub fn open(image: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct MountedData {
            root: String,
            owned: bool,
        }
        let MountedData { root, owned } = json(powershell(MOUNT, None, Some(image), None)?)?;
        let mut mounted = Self {
            root: PathBuf::new(),
            image: owned.then(|| image.to_owned()),
        };
        mounted.root = volume_root(&root)?;
        Ok(mounted)
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        if let Some(image) = self.image.as_deref() {
            let _ = powershell(
                "Dismount-DiskImage -ImagePath $env:TOMATO_USB_IMAGE | Out-Null",
                None,
                Some(image),
                None,
            );
        }
    }
}

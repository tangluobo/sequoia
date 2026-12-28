use anyhow::{Context, Result};
use std::{fs, path::Path};

pub(super) const NOTICES: &str = "Tomato.app/Contents/Resources/Notices";

pub(super) fn stage(stage: &Path, binaries: &Path, version: &str) -> Result<()> {
    let contents = stage.join("Tomato.app/Contents");
    let executable_dir = contents.join("MacOS");
    fs::create_dir_all(&executable_dir)?;
    fs::copy(binaries.join("tomato"), executable_dir.join("tomato"))
        .context("missing release binary tomato")?;
    fs::copy(binaries.join("tomato-cli"), stage.join("tomato-cli"))
        .context("missing release binary tomato-cli")?;
    let launcher = stage.join("tomato");
    fs::write(
        &launcher,
        "#!/bin/sh\nexec \"$(dirname \"$0\")/Tomato.app/Contents/MacOS/tomato\" \"$@\"\n",
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(launcher, fs::Permissions::from_mode(0o755))?;
    }
    fs::write(
        contents.join("Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict>\n\
             <key>CFBundleExecutable</key><string>tomato</string>\n\
             <key>CFBundleIdentifier</key><string>com.tangluobo.tomato</string>\n\
             <key>CFBundleName</key><string>Tomato</string>\n\
             <key>CFBundleShortVersionString</key><string>{version}</string>\n\
             <key>CFBundlePackageType</key><string>APPL</string>\n\
             <key>NSHighResolutionCapable</key><true/>\n\
             </dict></plist>\n"
        ),
    )?;
    fs::write(
        stage.join("README.txt"),
        "打开 Tomato.app 启动，也可在终端运行 ./tomato。\n\
         在终端运行 ./tomato-cli --help 使用命令行工具。lib 目录与命令行工具放在一起。\n\
         许可证及第三方声明位于 Tomato.app/Contents/Resources/Notices。\n",
    )?;
    Ok(())
}

pub(super) fn notice_path(source: &str) -> Option<&str> {
    if source.starts_with("docs/third-party/") {
        return source.strip_prefix("docs/");
    }
    if let Some(file) = source.strip_prefix("crates/ui-egui/assets/upstream/") {
        return Some(file);
    }
    match source {
        "LICENSE" | "LICENSE-TOMATO-ASSETS" | "licenses/mimalloc.txt" => Some(source),
        "docs/asset-notices.md" => Some("asset-notices.md"),
        "vendor/virtual-file-transfer/LICENSE.md" => {
            Some("third-party/virtual-file-transfer-LICENSE.md")
        }
        "vendor/librqbit/LICENSE" => Some("third-party/librqbit-LICENSE.txt"),
        "vendor/librqbit/TOMATO_PATCHES.json" => Some("third-party/librqbit-patches.json"),
        "vendor/hive-protocol/LICENSE" => Some("third-party/hive-protocol-LICENSE.txt"),
        "vendor/hive-protocol/source.json" => Some("third-party/hive-protocol-source.json"),
        "crates/services/assets/adb/LICENSE-scrcpy.txt"
        | "crates/services/assets/adb/NOTICE-scrcpy.txt" => {
            source.strip_prefix("crates/services/assets/adb/")
        }
        _ => None,
    }
}

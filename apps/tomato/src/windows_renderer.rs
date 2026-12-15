use eframe::egui_wgpu::wgpu::{Backends, Dx12SwapchainKind};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};

pub(crate) fn configure(options: &mut eframe::NativeOptions) {
    if std::env::var_os("WGPU_BACKEND").is_some() || std::env::var_os("WGPU_POWER_PREF").is_some() {
        return;
    }
    let preferred = preferred_backend();
    options.wgpu_preferred_backend = Some(preferred);
    if preferred == Backends::DX12 && std::env::var_os("WGPU_DX12_PRESENTATION_SYSTEM").is_none() {
        options.wgpu_preferred_dx12_presentation = Some(Dx12SwapchainKind::DxgiFromVisual);
    }
}

fn preferred_backend() -> Backends {
    let local_machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(version) = local_machine.open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
    else {
        return Backends::VULKAN;
    };
    let build = version
        .get_value::<String, _>("CurrentBuildNumber")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let is_windows_10_client = version
        .get_value::<u32, _>("CurrentMajorVersionNumber")
        .ok()
        == Some(10)
        && build.is_some_and(|build| (10_240..22_000).contains(&build))
        && version
            .get_value::<String, _>("InstallationType")
            .is_ok_and(|value| value == "Client");
    if is_windows_10_client {
        // DX12 avoided the IME-triggered fullscreen flicker in the tested RDP session.
        Backends::DX12
    } else {
        Backends::VULKAN
    }
}

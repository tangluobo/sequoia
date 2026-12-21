//! Read-only names associated with desktop windows. Game-specific lookups run only during discovery.

use super::Window;
use std::{
    collections::BTreeMap,
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use tomato_core::window_sync::RoleTitle;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HLOCAL, LocalFree},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoSetProxyBlanket, CoUninitialize, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
            },
            Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
            Variant::{VARIANT, VariantClear, VariantToString, VariantToUInt32},
            Wmi::{
                IWbemContext, IWbemLocator, WBEM_FLAG_CONNECT_USE_MAX_WAIT, WBEM_FLAG_FORWARD_ONLY,
                WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_S_TIMEDOUT, WbemLocator,
            },
        },
        UI::Shell::CommandLineToArgvW,
    },
    core::{BSTR, PCWSTR, PWSTR, w},
};

const XUNXIAN_EXE: &str = "tty3d.exe";
const REPARSE_POINT: u32 = 0x0400;

pub(super) fn identify(windows: &mut [Window], rule: Option<&RoleTitle>) {
    let mut executables = BTreeMap::new();
    for window in windows.iter() {
        executables
            .entry(window.process)
            .or_insert_with(|| executable(window.process));
    }
    let games: Vec<_> = executables
        .iter()
        .filter(|(_, path)| path.as_deref().is_some_and(is_xunxian))
        .map(|(&process, _)| process)
        .collect();
    let accounts = if games.is_empty() {
        BTreeMap::new()
    } else {
        xunxian_accounts(&games)
    };
    let mut roles = BTreeMap::new();
    for window in windows {
        let executable = executables.get(&window.process).and_then(Option::as_deref);
        window.game = executable.and_then(|path| {
            if is_xunxian(path) {
                Some("寻仙".into())
            } else {
                path.file_stem()
                    .map(|name| name.to_string_lossy().into_owned())
            }
        });
        let explicit = rule.and_then(|rule| rule.identify(&window.title));
        window.role = explicit
            .or_else(|| title_role(&window.title))
            .map(str::to_owned)
            .or_else(|| {
                let path = executable.filter(|path| is_xunxian(path))?;
                let account = accounts.get(&window.process)?;
                roles
                    .entry(window.process)
                    .or_insert_with(|| xunxian_role(path, account))
                    .clone()
            });
    }
}

fn is_xunxian(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(XUNXIAN_EXE))
}

fn title_role(title: &str) -> Option<&str> {
    // Only use a role explicitly labeled in the title when no game rule was configured.
    let name = [
        "角色：",
        "角色:",
        "角色名：",
        "角色名:",
        "Character:",
        "Role:",
    ]
    .into_iter()
    .find_map(|marker| title.split_once(marker).map(|(_, name)| name))?
    .split(['|', '｜', ']', '】'])
    .next()?
    .trim();
    valid_role(name).then_some(name)
}

fn valid_role(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

fn executable(process: u32) -> Option<PathBuf> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) }.ok()?;
    let mut buffer = vec![0u16; 2048];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    let _ = unsafe { CloseHandle(handle) };
    result.ok()?;
    Some(PathBuf::from(
        String::from_utf16(&buffer[..length as usize]).ok()?,
    ))
}

fn valid_account(account: &str) -> bool {
    (1..=32).contains(&account.len()) && account.bytes().all(|c| c.is_ascii_digit())
}

fn xunxian_accounts(processes: &[u32]) -> BTreeMap<u32, String> {
    read_xunxian_accounts(processes).unwrap_or_default()
}

fn read_xunxian_accounts(processes: &[u32]) -> Option<BTreeMap<u32, String>> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .ok()?;
    let _apartment = ComApartment;
    let locator: IWbemLocator =
        unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let empty = BSTR::new();
    let services = unsafe {
        locator.ConnectServer(
            &BSTR::from(r"ROOT\CIMV2"),
            &empty,
            &empty,
            &empty,
            WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
            &empty,
            None::<&IWbemContext>,
        )
    }
    .ok()?;
    unsafe {
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
    .ok()?;
    let process_filter = processes
        .iter()
        .map(|process| format!("ProcessId = {process}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let query = format!(
        "SELECT ProcessId, CommandLine FROM Win32_Process WHERE Name = 'tty3d.exe' AND ({process_filter})"
    );
    let records = unsafe {
        services.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(query),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None::<&IWbemContext>,
        )
    }
    .ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut accounts = BTreeMap::new();
    let mut command_line = vec![0u16; 32768];
    while Instant::now() < deadline && accounts.len() < processes.len() {
        let mut returned = 0;
        let mut item = [None];
        let result = unsafe { records.Next(100, &mut item, &mut returned) };
        if result.is_err() {
            break;
        }
        let Some(record) = item[0].take() else {
            if result.0 == WBEM_S_TIMEDOUT.0 {
                continue;
            }
            break;
        };
        let mut process = Property::default();
        let mut line = Property::default();
        if unsafe { record.Get(w!("ProcessId"), 0, &mut process.0, None, None) }.is_err() {
            continue;
        }
        let Ok(process) = (unsafe { VariantToUInt32(&process.0) }) else {
            continue;
        };
        if processes.contains(&process)
            && unsafe { record.Get(w!("CommandLine"), 0, &mut line.0, None, None) }.is_ok()
            && unsafe { VariantToString(&line.0, &mut command_line) }.is_ok()
            && let Some(account) = account_argument(&command_line)
        {
            accounts.insert(process, account);
        }
    }
    Some(accounts)
}

struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[derive(Default)]
struct Property(VARIANT);

impl Drop for Property {
    fn drop(&mut self) {
        let _ = unsafe { VariantClear(&mut self.0) };
    }
}

fn account_argument(line: &[u16]) -> Option<String> {
    if !line.contains(&0) {
        return None;
    }
    let mut count = 0;
    let argv = unsafe { CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count) };
    if argv.is_null() {
        return None;
    }
    // Only the argument after the exact `-q` flag leaves this reader.
    let account = unsafe { std::slice::from_raw_parts(argv, count.max(0) as usize) }
        .get(1..)
        .unwrap_or_default()
        .windows(2)
        .find(|pair| unsafe { pair[0].as_wide() } == [u16::from(b'-'), u16::from(b'q')])
        .and_then(|pair| unsafe { pair[1].to_string() }.ok())
        .filter(|account| valid_account(account));
    let _ = unsafe { LocalFree(Some(HLOCAL(argv.cast()))) };
    account
}

fn plain_directory(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|info| info.is_dir() && info.file_attributes() & REPARSE_POINT == 0)
}

fn xunxian_role(executable: &Path, account: &str) -> Option<String> {
    if !valid_account(account) {
        return None;
    }
    let mut root = executable.parent()?;
    if root
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("release"))
    {
        root = root.parent()?;
    }
    let cfg = root.join("cfg");
    let records = cfg.join(account);
    if !plain_directory(&cfg) || !plain_directory(&records) {
        return None;
    }
    let mut latest: Option<(SystemTime, String)> = None;
    let mut tied = false;
    for entry in fs::read_dir(records).ok()?.take(128).filter_map(Result::ok) {
        let path = entry.path();
        if !plain_directory(&path) {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_role(&name) {
            continue;
        }
        let last_write = fs::read_dir(&path)
            .ok()
            .into_iter()
            .flatten()
            .take(128)
            .filter_map(Result::ok)
            .filter_map(|entry| entry.metadata().ok())
            .filter(|info| info.is_file() && info.file_attributes() & REPARSE_POINT == 0)
            .filter_map(|info| info.modified().ok())
            .max()
            .or_else(|| entry.metadata().ok()?.modified().ok());
        let Some(last_write) = last_write else {
            continue;
        };
        match latest.as_ref().map(|(best, _)| last_write.cmp(best)) {
            Some(std::cmp::Ordering::Less) => {}
            Some(std::cmp::Ordering::Equal) => tied = true,
            _ => {
                latest = Some((last_write, name));
                tied = false;
            }
        }
    }
    if tied {
        None
    } else {
        latest.map(|(_, name)| name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::FileTimes;

    #[test]
    fn role_detection_uses_explicit_title_markers_and_numeric_accounts() {
        assert_eq!(title_role("游戏A | 角色：青岚 ｜ 二区"), Some("青岚"));
        assert_eq!(
            title_role("Game B | Character: Archivist ]"),
            Some("Archivist")
        );
        assert_eq!(title_role("陌生游戏 - 服务器 - 活动"), None);
        assert!(valid_account("123456"));
        assert!(!valid_account("../other"));
        assert!(is_xunxian(Path::new("D:/Games/Xunxian/release/TTY3D.EXE")));
        let line: Vec<_> = r#""D:\Fixture -q 123\tty3d.exe" -other "-q 123" -q "7654321""#
            .encode_utf16()
            .chain([0])
            .collect();
        assert_eq!(account_argument(&line).as_deref(), Some("7654321"));
    }

    #[test]
    #[ignore = "uses an owned sleeping tty3d.exe fixture named by TOMATO_ROLE_FIXTURE_EXE"]
    fn wmi_reads_only_the_owned_process_account() -> anyhow::Result<()> {
        use std::{
            os::windows::process::CommandExt,
            process::{Child, Command},
        };
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;

        struct OwnedChild(Child);
        impl Drop for OwnedChild {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let path =
            PathBuf::from(std::env::var_os("TOMATO_ROLE_FIXTURE_EXE").expect("an owned fixture"));
        assert!(is_xunxian(&path));
        let child = OwnedChild(
            Command::new(path)
                .creation_flags(CREATE_NO_WINDOW.0)
                .args(["-q", "7654321"])
                .spawn()?,
        );
        let process = child.0.id();
        let accounts = read_xunxian_accounts(&[process]).expect("local WMI query");
        assert_eq!(accounts.get(&process).map(String::as_str), Some("7654321"));
        Ok(())
    }

    #[test]
    fn xunxian_uses_the_latest_role_for_only_the_requested_account() -> std::io::Result<()> {
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let stamp = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!(
            "tomato-role-fixture-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        let fixture = Fixture(root);
        for (account, role, second) in [
            ("11", "旧角色", 10),
            ("11", "现用角色", 20),
            ("22", "另一账号", 25),
        ] {
            let path = fixture.0.join("cfg").join(account).join(role);
            fs::create_dir_all(&path)?;
            fs::File::create(path.join("settings.dat"))?.set_times(
                FileTimes::new().set_modified(
                    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + second),
                ),
            )?;
        }
        let game = fixture.0.join("release/tty3d.exe");
        assert_eq!(xunxian_role(&game, "11").as_deref(), Some("现用角色"));
        assert_eq!(xunxian_role(&game, "22").as_deref(), Some("另一账号"));
        assert_eq!(xunxian_role(&game, "../22"), None);
        Ok(())
    }
}

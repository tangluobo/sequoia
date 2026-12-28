//! SSH and SFTP operations for unattended certificate deployment.
use super::*;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use tokio::io::AsyncWriteExt;

pub(crate) async fn certificate(
    connection: &Connection,
    known_hosts: PathBuf,
    directory: &str,
    reload: &str,
    files: [(&str, &[u8]); 2],
) -> Result<()> {
    let (input, mut receiver) = mpsc::channel(1);
    drop(input); // Scheduled deployments cannot answer interactive authentication prompts.
    let events = Events {
        state: Arc::new(Mutex::new(Status::Connecting)),
        notifier: Default::default(),
    };
    let connect::Connected {
        session,
        _parents,
        _socket_guard,
    } = connect::authenticated(connection, known_hosts, &mut receiver, &events)
        .await
        .map_err(|error| safe_error("无法使用已保存的 SSH 配置连接部署主机", &error))?;
    let tools = tools::Contexts {
        session: Arc::new(session),
        sftp: Default::default(),
        editors: Default::default(),
    };
    let sftp = tools
        .sftp()
        .await
        .map_err(|error| safe_error("无法启动证书部署的 SFTP 会话", &error))?;
    let version = format!(".tomato-certificate-{}", uuid::Uuid::new_v4().simple());
    let stage = format!("{directory}/{version}");
    tools
        .exec(&format!(
            "umask 077; mkdir -p -- {} && mkdir -- {}",
            quote(directory),
            quote(&stage)
        ))
        .await
        .map_err(|error| safe_error("无法创建远程证书目录", &error))?;
    let uploaded = async {
        for (file, bytes) in files {
            let mut permissions = FileAttributes::empty();
            permissions.permissions = Some(0o600);
            let mut handle = sftp
                .open_with_flags_and_attributes(
                    format!("{stage}/{file}"),
                    OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                    permissions,
                )
                .await?;
            handle.write_all(bytes).await?;
            handle.close().await?;
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if let Err(error) = uploaded {
        for (file, _) in files {
            let _ = sftp.remove_file(format!("{stage}/{file}")).await;
        }
        let _ = sftp.remove_dir(&stage).await;
        return Err(safe_error("上传远程证书文件失败", &error));
    }
    // The remote process keeps the old files until the reload succeeds. Leave
    // the staging directory alone if the SSH connection drops during activation.
    tools
        .exec(&activation_script(
            directory,
            &version,
            reload,
            files.map(|(name, _)| name),
        ))
        .await
        .map_err(|error| {
            let stage = match error
                .downcast_ref::<tools::CommandFailed>()
                .and_then(|error| error.status)
            {
                Some(70) => "远端缺少 flock，无法锁定证书目录",
                Some(71) => "无法锁定远程证书目录，请检查目录权限或其他部署任务",
                Some(72) => "备份现有证书文件失败",
                Some(73) => "替换证书或私钥失败",
                Some(74) => "部署后命令执行失败，已尝试恢复原证书",
                Some(75) => "部署失败且恢复原证书失败，请检查远程证书目录",
                Some(76) => "无法进入远程部署目录",
                Some(77) => "远程暂存目录缺少证书或私钥",
                _ => "启用远程证书失败",
            };
            safe_error(stage, &error)
        })?;
    Ok(())
}

fn safe_error(stage: &str, error: &anyhow::Error) -> anyhow::Error {
    // Keep raw SSH output out of the certificate inventory. Reload commands can print secrets.
    let detail = format!("{error:#}").to_ascii_lowercase();
    let hint = if detail.contains("password is required") || detail.contains("terminal is required")
    {
        "部署后命令需要交互式认证，例如 sudo 密码或终端"
    } else if detail.contains("key values mismatch") {
        "服务检查发现证书和私钥不匹配"
    } else if detail.contains("cannot load certificate") {
        "服务无法加载证书，请检查服务配置中的证书路径和读取权限"
    } else if detail.contains("permission denied") || detail.contains("permissiondenied") {
        "远端拒绝访问，请检查 SSH 用户权限"
    } else if detail.contains("configuration file") && detail.contains("test failed") {
        "服务配置检查未通过"
    } else if detail.contains("command not found") || detail.contains(": not found") {
        "远端找不到所需命令"
    } else if detail.contains("read-only file system") {
        "目标文件系统为只读"
    } else if detail.contains("no space left on device") {
        "远端磁盘空间不足"
    } else if detail.contains("timeout") || detail.contains("timed out") || detail.contains("超时")
    {
        "操作超时"
    } else if detail.contains("connection refused") {
        "远端拒绝连接"
    } else if detail.contains("authentication") || detail.contains("认证") {
        "请检查已保存的认证方式和凭据"
    } else {
        return match error
            .downcast_ref::<super::tools::CommandFailed>()
            .and_then(|error| error.status)
        {
            Some(status) if !(70..=77).contains(&status) => {
                anyhow::anyhow!("{stage} · 远端退出码 {status}")
            }
            _ => anyhow::anyhow!("{stage}"),
        };
    };
    anyhow::anyhow!("{stage} · {hint}")
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn activation_script(
    directory: &str,
    version: &str,
    reload: &str,
    [certificate, private_key]: [&str; 2],
) -> String {
    format!(
        r#"set -eu
cd -- {} || exit 76
version={}
reload={}
certificate={}
private_key={}
previous="$version/previous"
[ -f "$version/$certificate" ] && [ -f "$version/$private_key" ] || exit 77
finish() {{
    status=$?
    trap - EXIT HUP INT TERM
    if [ "$status" -ne 0 ]; then
        restore_failed=0
        for file in "$certificate" "$private_key"; do
            [ ! -e "$version/$file" ] || continue
            if [ -e "$previous/$file" ] || [ -L "$previous/$file" ]; then
                mv -Tf -- "$previous/$file" "$file" || restore_failed=1
            else
                rm -f -- "$file" || restore_failed=1
            fi
        done
        [ "$restore_failed" -eq 0 ] || exit 75
    fi
    rm -f -- "$version/$certificate" "$version/$private_key" "$previous/$certificate" "$previous/$private_key" || :
    rmdir -- "$previous" "$version" 2>/dev/null || :
    exit "$status"
}}
trap finish EXIT
trap 'exit 1' HUP INT TERM
command -v flock >/dev/null 2>&1 || exit 70
exec 9<.
flock -w 10 9 || exit 71
mkdir -- "$previous" || exit 72
for file in "$certificate" "$private_key"; do
    if [ -L "$file" ] || [ -f "$file" ]; then
        cp -a -- "$file" "$previous/$file" || exit 72
    elif [ -e "$file" ]; then
        exit 72
    fi
done
mv -Tf -- "$version/$certificate" "$certificate" || exit 73
mv -Tf -- "$version/$private_key" "$private_key" || exit 73
if [ -n "$reload" ]; then sh -c "$reload" 9<&- || exit 74; fi"#,
        quote(directory),
        quote(version),
        quote(reload),
        quote(certificate),
        quote(private_key),
    )
}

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
        .context("无法使用已保存的 SSH 配置连接部署主机")?;
    let tools = tools::Contexts {
        session: Arc::new(session),
        sftp: Default::default(),
        editors: Default::default(),
    };
    let sftp = tools.sftp().await.context("无法启动证书部署的 SFTP 会话")?;
    let version = format!(".tomato-certificate-{}", uuid::Uuid::new_v4().simple());
    let stage = format!("{directory}/{version}");
    tools
        .exec(&format!(
            "umask 077; mkdir -p -- {} && mkdir -- {}",
            quote(directory),
            quote(&stage)
        ))
        .await
        .context("无法创建远程证书目录")?;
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
        return Err(error.context("上传远程证书文件失败"));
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
        .map_err(|_| anyhow::anyhow!("启用远程证书或执行部署命令失败，请检查目标目录和服务命令"))?;
    Ok(())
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
cd -- {}
version={}
reload={}
certificate={}
private_key={}
previous="$version/previous"
[ -f "$version/$certificate" ] && [ -f "$version/$private_key" ] || exit 1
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
        [ "$restore_failed" -eq 0 ] || exit "$status"
    fi
    rm -f -- "$version/$certificate" "$version/$private_key" "$previous/$certificate" "$previous/$private_key" || :
    rmdir -- "$previous" "$version" 2>/dev/null || :
    exit "$status"
}}
trap finish EXIT
trap 'exit 1' HUP INT TERM
exec 9<.
flock -w 10 9
mkdir -- "$previous"
for file in "$certificate" "$private_key"; do
    if [ -L "$file" ] || [ -f "$file" ]; then
        cp -a -- "$file" "$previous/$file"
    elif [ -e "$file" ]; then
        exit 1
    fi
done
mv -Tf -- "$version/$certificate" "$certificate"
mv -Tf -- "$version/$private_key" "$private_key"
if [ -n "$reload" ]; then sh -c "$reload" 9<&-; fi"#,
        quote(directory),
        quote(version),
        quote(reload),
        quote(certificate),
        quote(private_key),
    )
}

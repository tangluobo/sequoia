use super::*;
use std::collections::HashSet;
use tokio::net::TcpStream;
use tomato_core::ssh_terminal::{AntiIdle, Options};

fn client_config(connection: &Connection) -> Arc<client::Config> {
    let (keepalive_interval, keepalive_max) = match Options::from_connection(connection).anti_idle {
        AntiIdle::Protocol {
            seconds,
            max_missed,
        } => (Some(Duration::from_secs(seconds.into())), max_missed),
        AntiIdle::Off | AntiIdle::Text { .. } => (None, 3),
    };
    Arc::new(client::Config {
        keepalive_interval,
        keepalive_max,
        ..Default::default()
    })
}

async fn interactive_socket(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let socket = TcpStream::connect((host, port)).await?;
    // connect_stream receives an existing socket and cannot configure TCP itself.
    socket.set_nodelay(true)?;
    Ok(socket)
}

pub(super) struct Connected {
    pub session: client::Handle<Client>,
    pub _parents: Vec<client::Handle<Client>>,
    pub _socket_guard: SocketGuard,
}
pub(super) async fn authenticated(
    connection: &Connection,
    known_hosts: PathBuf,
    input: &mut mpsc::Receiver<Input>,
    events: &Events,
) -> Result<Connected> {
    authenticated_forward(connection, known_hosts, input, events, None).await
}
pub(super) async fn authenticated_forward(
    connection: &Connection,
    known_hosts: PathBuf,
    input: &mut mpsc::Receiver<Input>,
    events: &Events,
    forwards: Option<mpsc::Sender<russh::Channel<client::Msg>>>,
) -> Result<Connected> {
    let mut chain = vec![connection.clone()];
    if connection.flag("useSshTunnel") {
        let path = known_hosts.with_file_name("connections.json");
        let store = tokio::task::spawn_blocking(move || tomato_core::Store::load(&path)).await??;
        let mut seen = HashSet::from([connection.id.clone()]);
        while chain.last().is_some_and(|c| c.flag("useSshTunnel")) {
            ensure!(chain.len() < 16, "SSH 跳板层级超过 16 层");
            let id = chain
                .last()
                .context("缺少 SSH 目标")?
                .text("sshTunnelHostId");
            if id.is_empty()
                && let Some(jump) =
                    super::tunnel::Tunnel::inline_jump(chain.last().context("缺少 SSH 目标")?)
            {
                ensure!(seen.insert(jump.id.clone()), "SSH 跳板配置存在循环引用");
                chain.push(jump);
                continue;
            }
            ensure!(
                !id.is_empty() && seen.insert(id.to_string()),
                "SSH 跳板配置为空或存在循环引用"
            );
            let next = store
                .connections
                .iter()
                .find(|c| c.id == id)
                .context("找不到引用的 SSH 跳板连接")?;
            ensure!(
                matches!(next.kind(), "SSH" | "SFTP"),
                "跳板连接必须为 SSH/SFTP 类型"
            );
            chain.push(next.clone());
        }
    }
    chain.reverse();
    let first = chain.first().context("缺少 SSH 连接")?;
    let host = first.text("host").to_string();
    let port = u16::try_from(first.number("port"))?;
    let (mut session, guard) = tokio::time::timeout(Duration::from_secs(30), async {
        let socket = interactive_socket(&host, port).await?.into_std()?;
        let guard = SocketGuard(socket.try_clone()?);
        let socket = TcpStream::from_std(socket)?;
        let session = client::connect_stream(
            client_config(first),
            socket,
            Client {
                host,
                port,
                known_hosts: known_hosts.clone(),
                forwards: if chain.len() == 1 {
                    forwards.clone()
                } else {
                    None
                },
            },
        )
        .await?;
        Ok::<_, anyhow::Error>((session, guard))
    })
    .await
    .context("SSH 跳板或目标连接超时")??;
    auth::authenticate(&mut session, first, events, input).await?;
    let mut parents = Vec::new();
    for next in chain.iter().skip(1) {
        let host = next.text("host").to_string();
        let port = u16::try_from(next.number("port"))?;
        let channel =
            timed(session.channel_open_direct_tcpip(&host, u32::from(port), "127.0.0.1", 0))
                .await
                .context("跳板拒绝转发目标端口")?;
        let mut target = tokio::time::timeout(
            Duration::from_secs(30),
            client::connect_stream(
                client_config(next),
                channel.into_stream(),
                Client {
                    host,
                    port,
                    known_hosts: known_hosts.clone(),
                    forwards: if next.id == connection.id {
                        forwards.clone()
                    } else {
                        None
                    },
                },
            ),
        )
        .await
        .context("SSH 跳板后的目标连接超时")??;
        auth::authenticate(&mut target, next, events, input).await?;
        parents.push(session);
        session = target;
    }
    Ok(Connected {
        session,
        _parents: parents,
        _socket_guard: guard,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn interactive_ssh_enables_tcp_nodelay() -> Result<()> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let socket = interactive_socket("127.0.0.1", listener.local_addr()?.port()).await?;
        assert!(socket.nodelay()?);
        Ok(())
    }

    #[test]
    fn protocol_heartbeat_uses_the_session_values_and_text_mode_has_no_noop_timer() {
        let mut connection = Connection::new("SSH");
        assert_eq!(
            client_config(&connection).keepalive_interval,
            Some(Duration::from_secs(10))
        );
        let mut options = Options {
            anti_idle: AntiIdle::Protocol {
                seconds: 42,
                max_missed: 5,
            },
            ..Default::default()
        };
        connection.set(
            tomato_core::ssh_terminal::OPTIONS_KEY,
            serde_json::json!(options),
        );
        let config = client_config(&connection);
        assert_eq!(config.keepalive_interval, Some(Duration::from_secs(42)));
        assert_eq!(config.keepalive_max, 5);
        options.anti_idle = AntiIdle::Text {
            seconds: 20,
            idle_only: true,
            sequence: r"\e".into(),
        };
        connection.set(
            tomato_core::ssh_terminal::OPTIONS_KEY,
            serde_json::json!(options),
        );
        assert_eq!(client_config(&connection).keepalive_interval, None);
    }
}

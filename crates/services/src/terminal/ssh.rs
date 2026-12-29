//! Native asynchronous SSH. Credentials never enter process arguments or disk logs.
mod auth;
mod connect;
pub mod forwarding;
mod idle;
mod logon;
mod output;
mod prompt;
pub(crate) mod publish;
pub mod tools;
pub mod tunnel;
pub mod zmodem;
use super::{Output, Prompt, Status, command_line::Diagnostic};
use anyhow::{Context, Result, bail, ensure};
use russh::{ChannelMsg, client, keys};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use tomato_core::Connection;
use tomato_core::ssh_terminal::{BashStartup, Options, environment::Environment};
type Notifier = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;
static KNOWN_HOSTS_LOCK: Mutex<()> = Mutex::new(());
enum Input {
    Data {
        bytes: Vec<u8>,
        terminal_reply: bool,
    },
    InitializeBash(BashStartup),
    Answers(Vec<String>),
    Transfer(zmodem::Choice),
    PrepareUpload,
    CancelLogon,
    Diagnostic(Diagnostic),
}
pub struct RemoteTerminal {
    input: mpsc::Sender<Input>,
    size: tokio::sync::watch::Sender<(u16, u16)>,
    output: Arc<output::Buffer>,
    state: Arc<Mutex<Status>>,
    notifier: Notifier,
    task: tokio::task::JoinHandle<()>,
    requests: mpsc::Sender<tools::Request>,
    replies: mpsc::Receiver<tools::Reply>,
    next_request: u64,
    transfer: zmodem::Shared,
    logon_pending: Arc<AtomicBool>,
    environment_failed: Arc<AtomicBool>,
}
impl RemoteTerminal {
    pub(super) async fn stop(&mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
    pub fn try_read(&mut self) -> Option<Vec<u8>> {
        self.try_read_output().map(Output::into_bytes)
    }
    pub(super) fn try_read_output(&self) -> Option<Output> {
        self.output.pop()
    }
    pub fn start(
        runtime: &tokio::runtime::Handle,
        connection: Connection,
        known_hosts: PathBuf,
    ) -> Result<Self> {
        Self::start_sized(runtime, connection, known_hosts, super::DEFAULT_SIZE)
    }
    pub fn start_sized(
        runtime: &tokio::runtime::Handle,
        connection: Connection,
        known_hosts: PathBuf,
        size: (u16, u16),
    ) -> Result<Self> {
        let shell = connection.kind() != "SFTP";
        Self::start_with_options(runtime, connection, known_hosts, shell, size)
    }
    pub fn start_mode(
        runtime: &tokio::runtime::Handle,
        connection: Connection,
        known_hosts: PathBuf,
        shell: bool,
    ) -> Result<Self> {
        Self::start_with_options(runtime, connection, known_hosts, shell, super::DEFAULT_SIZE)
    }
    fn start_with_options(
        runtime: &tokio::runtime::Handle,
        connection: Connection,
        known_hosts: PathBuf,
        shell: bool,
        initial_size: (u16, u16),
    ) -> Result<Self> {
        ensure!(!connection.text("host").is_empty(), "SSH 主机不能为空");
        ensure!(
            !connection.text("username").is_empty(),
            "SSH 用户名不能为空"
        );
        let port = u16::try_from(connection.number("port"))?;
        ensure!(port > 0, "SSH 端口必须在 1–65535 之间");
        let (input, mut inputs) = mpsc::channel(32);
        let output = Arc::new(output::Buffer::default());
        let output_send = output.clone();
        let (size, size_recv) = tokio::sync::watch::channel(initial_size);
        let (requests, request_recv) = mpsc::channel(8);
        let (reply_send, replies) = mpsc::channel(8);
        let transfer = Arc::new(Mutex::new(zmodem::TransferState::Idle));
        let transfer_task = transfer.clone();
        let logon_pending = Arc::new(AtomicBool::new(false));
        let logon_task = logon_pending.clone();
        let environment_failed = Arc::new(AtomicBool::new(false));
        let environment_task = environment_failed.clone();
        let state = Arc::new(Mutex::new(Status::Connecting));
        let notifier: Notifier = Arc::new(Mutex::new(None));
        let events = Events {
            state: state.clone(),
            notifier: notifier.clone(),
        };
        let task = runtime.spawn(async move {
            let result = run(
                connection,
                known_hosts,
                &mut inputs,
                output_send.clone(),
                size_recv,
                &events,
                ToolIo {
                    requests: request_recv,
                    replies: reply_send,
                    transfer: transfer_task.clone(),
                    shell,
                    logon_pending: logon_task.clone(),
                    environment_failed: environment_task,
                },
            )
            .await;
            logon_task.store(false, Ordering::Release);
            if let Ok(mut transfer) = transfer_task.lock()
                && let Some(upload) = transfer.upload()
            {
                let error = "SSH 连接已关闭，传输未完成";
                *transfer = zmodem::TransferState::Failed(error.into());
                let _ = output_send.try_push(Output::Stream(zmodem::terminal_notice(&format!(
                    "{}失败: {error}",
                    zmodem::direction(upload)
                ))));
            }
            events.set(match result {
                Ok(()) => Status::Exited,
                Err(error) => Status::Failed(format!("{error:#}")),
            });
        });
        Ok(Self {
            input,
            size,
            output,
            state,
            notifier,
            task,
            requests,
            replies,
            next_request: 0,
            transfer,
            logon_pending,
            environment_failed,
        })
    }
    pub fn logon_pending(&self) -> bool {
        self.logon_pending.load(Ordering::Acquire)
    }
    pub fn environment_failed(&self) -> bool {
        self.environment_failed.load(Ordering::Acquire)
    }
    pub(super) fn cancel_logon(&self) -> Result<()> {
        self.input
            .try_send(Input::CancelLogon)
            .map_err(|_| anyhow::anyhow!("SSH 输入队列已满或会话已关闭"))
    }
    pub fn run_diagnostic(&self, diagnostic: Diagnostic) -> Result<()> {
        ensure!(self.status() == Status::Ready, "SSH 尚未连接");
        self.input
            .try_send(Input::Diagnostic(diagnostic))
            .map_err(|_| anyhow::anyhow!("SSH 输入队列已满或会话已关闭"))
    }
    pub fn request(&mut self, operation: tools::Operation) -> Result<u64> {
        ensure!(self.status() == Status::Ready, "SSH 尚未连接");
        self.next_request = self
            .next_request
            .checked_add(1)
            .context("SSH 请求编号耗尽")?;
        let id = self.next_request;
        self.requests
            .try_send(tools::Request {
                id,
                operation,
                response: None,
            })
            .map_err(|_| anyhow::anyhow!("SSH 管理队列忙，请稍后重试"))?;
        Ok(id)
    }
    pub fn document_client(&self) -> crate::files::document::Client {
        crate::files::document::Client(self.requests.clone())
    }
    pub fn try_reply(&mut self) -> Option<tools::Reply> {
        self.replies.try_recv().ok()
    }
    pub fn transfer_state(&self) -> zmodem::TransferState {
        self.transfer
            .lock()
            .map(|s| s.clone())
            .unwrap_or(zmodem::TransferState::Idle)
    }
    pub fn prepare_upload(&self) -> Result<()> {
        self.input
            .try_send(Input::PrepareUpload)
            .map_err(|_| anyhow::anyhow!("SSH 传输队列忙"))
    }
    pub fn transfer_choice(&self, choice: zmodem::Choice) -> Result<()> {
        self.input
            .try_send(Input::Transfer(choice))
            .map_err(|_| anyhow::anyhow!("SSH 传输队列忙，请稍后重试"))
    }
    pub fn on_output(&self, callback: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut value) = self.notifier.lock() {
            *value = Some(Arc::new(callback));
        }
        Events {
            state: self.state.clone(),
            notifier: self.notifier.clone(),
        }
        .wake();
    }
    pub fn status(&self) -> Status {
        self.state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| Status::Failed("SSH 状态锁失效".into()))
    }
    pub fn write(&self, text: &str) -> Result<()> {
        self.write_bytes(text.as_bytes())
    }
    pub(super) fn write_bytes(&self, data: &[u8]) -> Result<()> {
        self.queue_data(data, false)
    }
    pub(super) fn reply_to_terminal(&self, data: &[u8]) -> Result<()> {
        self.queue_data(data, true)
    }
    fn queue_data(&self, data: &[u8], terminal_reply: bool) -> Result<()> {
        ensure!(self.status() == Status::Ready, "SSH 尚未连接");
        ensure!(
            data.len() <= 1024 * 1024,
            "单次终端输入最多 1 MiB，请分批粘贴"
        );
        self.input
            .try_send(Input::Data {
                bytes: data.to_vec(),
                terminal_reply,
            })
            .map_err(|_| anyhow::anyhow!("SSH 输入队列已满或会话已关闭"))?;
        Ok(())
    }
    pub fn initialize_bash(&self, startup: BashStartup) -> Result<()> {
        self.input
            .try_send(Input::InitializeBash(startup))
            .map_err(|_| anyhow::anyhow!("SSH 初始化队列已满或会话已关闭"))
    }
    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        self.size.send((rows, cols)).context("SSH 会话已关闭")
    }
    pub fn answer(&self, answers: Vec<String>) -> Result<()> {
        let previous = self.status();
        ensure!(
            matches!(previous, Status::Authentication { .. }),
            "SSH 当前没有等待输入的认证请求"
        );
        let events = Events {
            state: self.state.clone(),
            notifier: self.notifier.clone(),
        };
        events.set(Status::Connecting);
        if self.input.try_send(Input::Answers(answers)).is_err() {
            events.set(previous);
            bail!("SSH 认证队列已关闭");
        }
        Ok(())
    }
}
impl Drop for RemoteTerminal {
    fn drop(&mut self) {
        self.task.abort();
    }
}
struct Events {
    state: Arc<Mutex<Status>>,
    notifier: Notifier,
}
impl Events {
    fn set(&self, state: Status) {
        if let Ok(mut target) = self.state.lock() {
            *target = state;
        }
        self.wake();
    }
    fn wake(&self) {
        let callback = self.notifier.lock().ok().and_then(|n| n.clone());
        if let Some(callback) = callback {
            callback();
        }
    }
    async fn ask(
        &self,
        title: String,
        prompts: Vec<Prompt>,
        input: &mut mpsc::Receiver<Input>,
    ) -> Result<Vec<String>> {
        self.set(Status::Authentication { title, prompts });
        while let Some(message) = input.recv().await {
            if let Input::Answers(values) = message {
                return Ok(values);
            }
        }
        bail!("SSH 认证已取消")
    }
}
struct Client {
    host: String,
    port: u16,
    known_hosts: PathBuf,
    forwards: Option<mpsc::Sender<russh::Channel<client::Msg>>>,
}
struct SocketGuard(std::net::TcpStream);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}
impl client::Handler for Client {
    type Error = anyhow::Error;
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _address: &str,
        _port: u32,
        _origin: &str,
        _origin_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<()> {
        if let Some(sender) = &self.forwards
            && let Ok(permit) = sender.try_reserve()
        {
            reply.accept().await;
            permit.send(channel);
        }
        Ok(())
    }
    async fn check_server_key(
        &mut self,
        key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool> {
        let public = key.public_key();
        let host = self.host.clone();
        let port = self.port;
        let path = self.known_hosts.clone();
        tokio::task::spawn_blocking(move || -> Result<bool> {
            let _guard = KNOWN_HOSTS_LOCK
                .lock()
                .map_err(|_| anyhow::anyhow!("SSH 主机记录锁失效"))?;
            if !keys::check_known_hosts_path(&host, port, &public, &path)
                .context("SSH 主机密钥与记录不一致")?
            {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                keys::known_hosts::learn_known_hosts_path(&host, port, &public, &path)?;
            }
            Ok(true)
        })
        .await?
    }
}
async fn run(
    connection: Connection,
    known_hosts: PathBuf,
    input: &mut mpsc::Receiver<Input>,
    output: Arc<output::Buffer>,
    mut size: tokio::sync::watch::Receiver<(u16, u16)>,
    events: &Events,
    mut tools: ToolIo,
) -> Result<()> {
    let options = Options::from_connection(&connection);
    let environment = Environment::from_connection(&connection);
    let fixed_size = options.terminal_type.fixed_size();
    let connect::Connected {
        session,
        _parents,
        _socket_guard,
    } = connect::authenticated(&connection, known_hosts, input, events).await?;
    let mut logon = logon::Progress::new(
        tomato_core::ssh_terminal::logon::Logon::from_connection(&connection),
        tools.shell && connection.kind() == "SSH",
    )?;
    let ordinary_shell = tools.shell && connection.kind() == "SSH" && !logon.pending();
    let mut transfer = zmodem::Bridge::new(tools.transfer.clone(), output.clone());
    let mut channel = if !tools.shell {
        None
    } else {
        Some(timed(session.channel_open_session()).await?)
    };
    if let Some(channel) = &mut channel {
        let (rows, cols) = fixed_size.unwrap_or(*size.borrow_and_update());
        channel
            .request_pty(
                true,
                options.terminal_type.name(),
                u32::from(cols),
                u32::from(rows),
                0,
                0,
                // Match TerminalView's Backspace byte. Without VERASE, the
                // server's default (often DEL) leaves ^H in canonical reads
                // even when Readline at the shell prompt accepts it.
                &[(russh::Pty::VERASE, u32::from(options.backspace.byte()))],
            )
            .await?;
        acknowledge(channel, "终端尺寸协商", events, &mut transfer, None).await?;
        channel.request_shell(true).await?;
        acknowledge(
            channel,
            "Shell 启动",
            events,
            &mut transfer,
            Some(&mut logon),
        )
        .await?;
        logon.start();
        if !transfer.active()
            && !transfer.has_prefix()
            && let Some(reply) = logon.reply()
        {
            channel.data(reply.as_slice()).await?;
        }
    }
    let contexts = Arc::new(tools::Contexts {
        session: Arc::new(session),
        sftp: tokio::sync::OnceCell::new(),
        editors: Default::default(),
    });
    let mut jobs = tokio::task::JoinSet::new();

    let mut transfer_timer = tokio::time::interval(Duration::from_secs(2));
    transfer_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut edit_timer = tokio::time::interval(Duration::from_secs(1));
    edit_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut health_timer = tokio::time::interval(Duration::from_secs(5));
    health_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut idle = idle::Timer::new(&options.anti_idle, channel.is_some())?;
    let mut shell_startup =
        ordinary_shell.then(|| tokio::time::Instant::now() + Duration::from_secs(20));
    let mut startup_output: Option<prompt::StartupOutput> = None;
    tools
        .logon_pending
        .store(logon.pending(), Ordering::Release);
    if ordinary_shell && environment.enabled && environment.validate().is_err() {
        tools.environment_failed.store(true, Ordering::Release);
    }
    events.set(Status::Ready);
    loop {
        tokio::select! {
            _=health_timer.tick()=>ensure!(!contexts.session.is_closed(), "SSH/SFTP 连接已断开"),
            request=tools.requests.recv()=>if let Some(request)=request {
                if jobs.len()>=4 {tools::request_reply(&tools.replies,request.id,request.response,Err(anyhow::anyhow!("最多同时执行四项 SSH 操作，请稍后重试"))).await;events.wake();}else{
                    let contexts=contexts.clone();let sender=tools.replies.clone();let notifier=events.notifier.clone();
                    jobs.spawn(async move {let result=contexts.execute(request.operation).await;tools::request_reply(&sender,request.id,request.response,result).await;let callback=notifier.lock().ok().and_then(|n|n.clone());if let Some(callback)=callback{callback();}});
                }
            },
            _=jobs.join_next(),if !jobs.is_empty()=>{},
            _=edit_timer.tick(),if contexts.editors.active() && jobs.len()<4=>{let contexts=contexts.clone();let sender=tools.replies.clone();let notifier=events.notifier.clone();jobs.spawn(async move {let result=contexts.sync_edits().await;let result=match result{Ok(None)=>return,Ok(Some(text))=>Ok(tools::Output::Done(text)),Err(error)=>Err(error)};tools::reply(&sender,0,result).await;if let Some(callback)=notifier.lock().ok().and_then(|n|n.clone()){callback();}});},
            _=tokio::time::sleep(Duration::from_millis(50)),if transfer.has_prefix()=>{transfer.flush_text(events).await;},
            _=transfer_timer.tick(),if transfer.active()=>{if let Some(channel)=&channel && let Err(error)=transfer.tick(channel,events).await {transfer.cancel(channel,Some(format!("{error:#}")),events).await;}},
            _=idle.wait(),if startup_output.is_none()=>{
                if let Some(data)=idle.tick()
                    && let Some(channel)=&channel
                    && !logon.pending()
                    && !transfer.active() && !transfer.has_prefix()
                {
                    shell_startup = None;
                    channel.data(data).await?;
                }
            },
            _=logon.timed_out()=>{
                logon.cancel();
                if let Ok(true) = output.try_push(Output::Stream("\r\n[SSH] 自动登录等待超时。\r\n".as_bytes().to_vec())) {
                    events.wake();
                }
            },
            _=async {
                match &startup_output {
                    Some(output) => tokio::time::sleep_until(output.deadline()).await,
                    None => std::future::pending().await,
                }
            }=>{
                if let Some(output)=startup_output.take() && let Some(channel)=&channel {
                    let finished=output.flush();
                    if finished.environment_failed {
                        tools.environment_failed.store(true, Ordering::Release);
                        events.wake();
                    }
                    transfer.feed(&finished.bytes,channel,events).await?;
                }
            },
            // Preserve the order of the first keystrokes and the prompt output. The existing
            // bounded input channel holds keystrokes for the short startup exchange.
            message=input.recv(),if startup_output.is_none()=>match message {
                Some(Input::PrepareUpload)=>{
                    shell_startup = None;
                    logon.cancel();
                    transfer.prepare_upload(events).await;
                },
                Some(Input::Transfer(choice))=>{
                    shell_startup = None;
                    if let Some(channel)=&channel && let Err(error)=transfer.choice(choice,channel,events).await {
                        transfer.cancel(channel,Some(format!("{error:#}")),events).await;
                    }
                },
                Some(Input::InitializeBash(startup))=>{
                    if shell_startup.take().is_some_and(|deadline| tokio::time::Instant::now() <= deadline)
                        && !transfer.active() && !transfer.has_prefix()
                        && let Some(channel)=&channel
                        && let Some((command,output))=prompt::startup_command(&options, &environment, startup)
                    {
                        channel.data(command.as_bytes()).await?;
                        startup_output=Some(output);
                    }
                },
                Some(Input::Data { bytes: data, terminal_reply })=>if let Some(channel)=&channel {
                    if !terminal_reply { shell_startup = None; }
                    idle.activity();
                    let interrupt = data.contains(&3);
                    if interrupt {
                        logon.cancel();
                    }
                    if transfer.active() {
                        if interrupt {
                            transfer.cancel(channel,None,events).await;
                            channel.data(&[3][..]).await?;
                        }
                    } else {
                        transfer.flush_text(events).await;
                        channel.data(data.as_slice()).await?;
                    }
                },
                Some(Input::CancelLogon)=>{
                    shell_startup = None;
                    logon.cancel();
                },
                Some(Input::Diagnostic(diagnostic))=>{
                    if jobs.len() >= 4 || transfer.active() || logon.pending() {
                        let _ = output.try_push(Output::Diagnostic(diagnostic_output(
                            diagnostic, Err(anyhow::anyhow!("SSH 会话正忙，请稍后重试")),
                        )));
                        events.wake();
                    } else {
                        let contexts = contexts.clone();
                        let output = output.clone();
                        let notifier = events.notifier.clone();
                        jobs.spawn(async move {
                            let result = contexts.exec(diagnostic.command()).await;
                            if output.push(Output::Diagnostic(diagnostic_output(diagnostic, result))).await {
                                let callback = notifier.lock().ok().and_then(|n| n.clone());
                                if let Some(callback) = callback { callback(); }
                            }
                        });
                    }
                },
                Some(Input::Answers(_))=>{},None=>break},
            changed=size.changed(),if startup_output.is_none()=>{
                if changed.is_err(){break;}
                let (rows,cols)=*size.borrow_and_update();
                if fixed_size.is_none() && let Some(channel)=&channel {
                    channel.window_change(u32::from(cols),u32::from(rows),0,0).await?;
                }
            },
            message=async {match &mut channel {Some(channel)=>channel.wait().await,None=>std::future::pending().await}}=>match message {
                Some(ChannelMsg::Data{data}|ChannelMsg::ExtendedData{data,..})=>{
                    idle.activity();
                    if let Some(channel)=&channel {
                        let filtered;
                        let data=if let Some(output)=&mut startup_output {
                            match output.receive(&data) {
                                Some(prompt::Progress::SendEnvironment(payload)) => {
                                    channel.data(payload.as_slice()).await?;
                                    continue;
                                }
                                Some(prompt::Progress::Finished(finished)) => {
                                    startup_output=None;
                                    if finished.environment_failed {
                                        tools.environment_failed.store(true, Ordering::Release);
                                        events.wake();
                                    }
                                    filtered=finished.bytes;
                                }
                                None => continue,
                            }
                            filtered.as_slice()
                        } else {
                            data.as_ref()
                        };
                        let was_text = !transfer.active() && !transfer.has_prefix();
                        if let Err(error)=transfer.feed(data,channel,events).await {
                            transfer.cancel(channel,Some(format!("{error:#}")),events).await;
                        }
                        if transfer.active() {
                            logon.cancel();
                        } else if was_text && !transfer.has_prefix() {
                            logon.observe(data);
                            if let Some(reply)=logon.reply() {
                                channel.data(reply.as_slice()).await?;
                            }
                        }
                    }
                },
                Some(ChannelMsg::Close)|None=>break,
                Some(ChannelMsg::ExitStatus{exit_status}) if exit_status!=0=>bail!("SSH shell 已退出，状态码 {exit_status}"),_=>{}
            }
        }
        if tools.logon_pending.swap(logon.pending(), Ordering::AcqRel) != logon.pending() {
            events.wake();
        }
    }
    if let Some(output) = startup_output
        && let Some(channel) = &channel
    {
        transfer
            .feed(&output.flush().bytes, channel, events)
            .await?;
    }
    let _ = contexts
        .session
        .disconnect(russh::Disconnect::ByApplication, "", "")
        .await;
    Ok(())
}

struct ToolIo {
    requests: mpsc::Receiver<tools::Request>,
    replies: mpsc::Sender<tools::Reply>,
    transfer: zmodem::Shared,
    shell: bool,
    logon_pending: Arc<AtomicBool>,
    environment_failed: Arc<AtomicBool>,
}

fn diagnostic_output(diagnostic: Diagnostic, result: Result<String>) -> Vec<u8> {
    let text = result.unwrap_or_else(|error| format!("{error:#}"));
    let mut output = format!("\r\n{}\r\n", diagnostic.command());
    for ch in text.chars().take(8192) {
        match ch {
            '\n' => output.push_str("\r\n"),
            '\t' => output.push(' '),
            ch if !ch.is_control() => output.push(ch),
            _ => {}
        }
    }
    if !output.ends_with("\r\n") {
        output.push_str("\r\n");
    }
    output.into_bytes()
}

async fn timed<T>(
    future: impl std::future::Future<Output = std::result::Result<T, russh::Error>>,
) -> Result<T> {
    Ok(tokio::time::timeout(Duration::from_secs(30), future)
        .await
        .context("SSH 认证或通道请求超时")??)
}

async fn acknowledge(
    channel: &mut russh::Channel<client::Msg>,
    operation: &str,
    events: &Events,
    transfer: &mut zmodem::Bridge,
    mut logon: Option<&mut logon::Progress>,
) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Failure) => bail!("SSH 服务端拒绝{operation}"),
                Some(ChannelMsg::Close) | None => bail!("SSH 在{operation}时关闭了通道"),
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                    let was_text = !transfer.active() && !transfer.has_prefix();
                    transfer.feed(&data, channel, events).await?;
                    if was_text
                        && !transfer.active()
                        && !transfer.has_prefix()
                        && let Some(logon) = logon.as_deref_mut()
                    {
                        logon.observe(&data);
                    }
                }
                _ => {}
            }
        }
    })
    .await
    .with_context(|| format!("SSH {operation}超时"))?
}

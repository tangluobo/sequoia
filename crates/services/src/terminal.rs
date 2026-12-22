//! Terminal transport adapter: local PTY and native SSH share one UI contract.
pub mod command_line;
mod desktop;
pub mod key_action;
mod local;
pub mod local_ports;
pub mod ssh;
mod tn3270;
use anyhow::Result;
pub use desktop::launch_desktop;
use tomato_core::Connection;

pub const DEFAULT_SIZE: (u16, u16) = (32, 120);
pub const TN3270_SIZE: (u16, u16) = tn3270::SIZE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub label: String,
    pub echo: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Ready,
    Authentication { title: String, prompts: Vec<Prompt> },
    Exited,
    Failed(String),
}

pub enum Output {
    Stream(Vec<u8>),
    Diagnostic(Vec<u8>),
}

impl Output {
    fn into_bytes(self) -> Vec<u8> {
        match self {
            Self::Stream(bytes) | Self::Diagnostic(bytes) => bytes,
        }
    }
}

pub struct Terminal {
    backend: Backend,
}
enum Backend {
    Local(local::LocalTerminal),
    Ssh(ssh::RemoteTerminal),
    Tn3270(tn3270::Session),
    Files(crate::files::session::FileSession),
}
impl Terminal {
    /// Stop actors before awaiting their upload cleanup; ConPTY teardown can
    /// flush output synchronously, so release it on the blocking pool.
    pub async fn shutdown(self) {
        match self.backend {
            Backend::Files(mut session) => session.stop().await,
            Backend::Ssh(mut session) => session.stop().await,
            Backend::Tn3270(mut session) => session.stop().await,
            Backend::Local(session) => {
                let _ = tokio::task::spawn_blocking(move || session.shutdown()).await;
            }
        }
    }
    pub fn start_tools(connection: &Connection, runtime: &tokio::runtime::Handle) -> Result<Self> {
        if !matches!(connection.kind(), "SSH" | "SFTP") {
            return Self::start(connection, runtime);
        }
        Ok(Self {
            backend: Backend::Ssh(ssh::RemoteTerminal::start_mode(
                runtime,
                connection.clone(),
                tomato_core::Store::default_path().with_file_name("known_hosts"),
                false,
            )?),
        })
    }
    pub fn start(connection: &Connection, runtime: &tokio::runtime::Handle) -> Result<Self> {
        Self::start_sized(connection, runtime, DEFAULT_SIZE)
    }

    /// Start with the viewport's current (rows, columns), including on reconnect.
    pub fn start_sized(
        connection: &Connection,
        runtime: &tokio::runtime::Handle,
        size: (u16, u16),
    ) -> Result<Self> {
        let backend = if matches!(connection.kind(), "SSH" | "SFTP") {
            Backend::Ssh(ssh::RemoteTerminal::start_sized(
                runtime,
                connection.clone(),
                tomato_core::Store::default_path().with_file_name("known_hosts"),
                size,
            )?)
        } else if connection.kind() == "TN3270" {
            Backend::Tn3270(tn3270::Session::start(connection, runtime)?)
        } else if matches!(
            connection.kind(),
            "LOCAL_DIRECTORY" | "FTP" | "S3" | "ALIYUN_OSS"
        ) {
            Backend::Files(crate::files::session::FileSession::start(
                runtime,
                connection.clone(),
            ))
        } else {
            Backend::Local(local::LocalTerminal::start(connection, size)?)
        };
        Ok(Self { backend })
    }
    pub fn from_file_session(session: crate::files::session::FileSession) -> Self {
        Self {
            backend: Backend::Files(session),
        }
    }
    pub async fn stop_file_session(&mut self) {
        if let Backend::Files(session) = &mut self.backend {
            session.stop().await;
        }
    }
    pub fn on_output(&self, callback: impl Fn() + Send + Sync + 'static) {
        match &self.backend {
            Backend::Local(t) => t.on_output(callback),
            Backend::Ssh(t) => t.on_output(callback),
            Backend::Tn3270(t) => t.on_output(callback),
            Backend::Files(t) => t.on_output(callback),
        }
    }
    pub fn try_read(&mut self) -> Option<Vec<u8>> {
        self.try_read_output().map(Output::into_bytes)
    }
    pub fn try_read_output(&mut self) -> Option<Output> {
        match &mut self.backend {
            Backend::Local(t) => t.output.try_recv().ok().map(Output::Stream),
            Backend::Ssh(t) => t.output.try_recv().ok(),
            Backend::Tn3270(t) => t.try_read().map(Output::Stream),
            Backend::Files(_) => None,
        }
    }
    pub fn write(&self, text: &str) -> Result<()> {
        self.write_bytes(text.as_bytes())
    }
    pub fn ssh_command_ready(&self) -> bool {
        matches!(&self.backend, Backend::Ssh(terminal)
            if terminal.status() == Status::Ready && !terminal.logon_pending()
                && terminal.transfer_state().upload().is_none())
    }
    pub fn send_ssh_command(&self, text: &str, bracketed: bool) -> Result<()> {
        command_line::validate(text)?;
        self.send_ssh_input(text, bracketed)
    }
    pub fn run_ssh_diagnostic(&self, diagnostic: command_line::Diagnostic) -> Result<()> {
        anyhow::ensure!(self.ssh_command_ready(), "SSH 终端尚未就绪");
        let Backend::Ssh(terminal) = &self.backend else {
            anyhow::bail!("诊断需要 SSH 会话");
        };
        terminal.run_diagnostic(diagnostic)
    }
    pub fn send_ssh_broadcast(
        &self,
        batch: &command_line::Broadcast,
        bracketed: bool,
    ) -> Result<()> {
        self.send_ssh_input(&batch.0, bracketed)
    }
    fn send_ssh_input(&self, text: &str, bracketed: bool) -> Result<()> {
        anyhow::ensure!(self.ssh_command_ready(), "SSH 终端尚未就绪");
        let input = if bracketed {
            format!("\x1b[200~{text}\x1b[201~\r")
        } else {
            format!("{text}\r")
        };
        self.write(&input)
    }
    pub fn logon_pending(&self) -> bool {
        matches!(&self.backend, Backend::Ssh(terminal) if terminal.logon_pending())
    }
    pub fn environment_failed(&self) -> bool {
        matches!(&self.backend, Backend::Ssh(terminal) if terminal.environment_failed())
    }
    pub fn cancel_logon(&self) -> Result<()> {
        if let Backend::Ssh(terminal) = &self.backend {
            terminal.cancel_logon()?;
        }
        Ok(())
    }
    pub fn initialize_bash(&self, startup: tomato_core::ssh_terminal::BashStartup) -> Result<()> {
        if let Backend::Ssh(terminal) = &self.backend {
            terminal.initialize_bash(startup)?;
        }
        Ok(())
    }
    pub fn reply_to_terminal(&self, bytes: &[u8]) -> Result<()> {
        match &self.backend {
            Backend::Ssh(terminal) => terminal.reply_to_terminal(bytes),
            _ => self.write_bytes(bytes),
        }
    }
    pub fn write_bytes(&self, bytes: &[u8]) -> Result<()> {
        match &self.backend {
            Backend::Local(t) => t.write(std::str::from_utf8(bytes)?),
            Backend::Ssh(t) => t.write_bytes(bytes),
            Backend::Tn3270(t) => t.write(bytes),
            Backend::Files(_) => anyhow::bail!("文件浏览器没有终端输入"),
        }
    }
    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        match &self.backend {
            Backend::Local(t) => t.resize(rows, cols),
            Backend::Ssh(t) => t.resize(rows, cols),
            Backend::Files(_) | Backend::Tn3270(_) => Ok(()),
        }
    }
    pub fn status(&mut self) -> Status {
        match &mut self.backend {
            Backend::Local(t) => t.status(),
            Backend::Ssh(t) => t.status(),
            Backend::Tn3270(t) => t.status(),
            Backend::Files(t) => t.status(),
        }
    }
    pub fn answer(&self, answers: Vec<String>) -> Result<()> {
        match &self.backend {
            Backend::Ssh(t) => t.answer(answers),
            _ => anyhow::bail!("本地终端不需要 SSH 认证"),
        }
    }
    pub fn tool_request(&mut self, operation: ssh::tools::Operation) -> Result<u64> {
        match &mut self.backend {
            Backend::Ssh(t) => t.request(operation),
            Backend::Files(t) => t.request(operation),
            _ => anyhow::bail!("此功能需要 SSH 会话"),
        }
    }
    pub fn document_client(&self) -> Option<crate::files::document::Client> {
        match &self.backend {
            Backend::Ssh(session) => Some(session.document_client()),
            Backend::Files(session) => Some(session.document_client()),
            _ => None,
        }
    }
    pub fn try_tool_reply(&mut self) -> Option<ssh::tools::Reply> {
        match &mut self.backend {
            Backend::Ssh(t) => t.try_reply(),
            Backend::Files(t) => t.try_reply(),
            _ => None,
        }
    }
    pub fn transfer_state(&self) -> ssh::zmodem::TransferState {
        match &self.backend {
            Backend::Ssh(t) => t.transfer_state(),
            _ => ssh::zmodem::TransferState::Idle,
        }
    }
    pub fn prepare_upload(&self) -> Result<()> {
        match &self.backend {
            Backend::Ssh(t) => t.prepare_upload(),
            _ => Ok(()),
        }
    }
    pub fn transfer_choice(&self, choice: ssh::zmodem::Choice) -> Result<()> {
        match &self.backend {
            Backend::Ssh(t) => t.transfer_choice(choice),
            _ => anyhow::bail!("ZModem 需要 SSH 会话"),
        }
    }
}

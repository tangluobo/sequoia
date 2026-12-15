//! User-invoked local keyboard actions. Programs receive argument vectors
//! directly. Python scripts can use the active terminal through a small pipe.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::mpsc,
};
use tomato_core::ssh_terminal::keymap::{Kind, LocalAction};

const SCRIPT: &str = include_str!("key_action.py");
const MAX_MESSAGE: usize = 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires a local Python 3 interpreter on PATH"]
    async fn securecrt_python_fixture_can_wait_and_send_through_the_terminal_pipe() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("fixture.py");
        std::fs::write(
            &path,
            r#"
assert crt.Session.Connected
assert crt.Arguments.Count == 1
assert crt.Screen.WaitForString('fixture> ', 3)
crt.Screen.Send(crt.Arguments.GetArg(0) + '\r')
"#,
        )?;
        let (data, terminal) = mpsc::channel(4);
        let (events, mut replies) = mpsc::channel(4);
        data.send(b"\x1b[32mfix".to_vec()).await?;
        data.send(b"ture> \x1b[0m".to_vec()).await?;
        let child = python(&path, &["fixture-answer".into()])?;
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run_python(child, terminal, &events, &|| {}),
        )
        .await??;
        match replies.try_recv()? {
            Event::Send(value) => assert_eq!(value, "fixture-answer\r"),
            Event::Finished(_) => anyhow::bail!("Python did not send terminal input"),
        }
        Ok(())
    }
}

pub enum Event {
    Send(String),
    Finished(Result<()>),
}

pub struct Task {
    output: mpsc::Receiver<Event>,
    screen: mpsc::Sender<Vec<u8>>,
    observing: bool,
    task: tokio::task::JoinHandle<()>,
}

impl Task {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        action: LocalAction,
        directory: Option<PathBuf>,
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (events, output) = mpsc::channel(16);
        let (screen, terminal) = mpsc::channel(16);
        let observing =
            action.kind == Kind::Script && extension(&action.path).eq_ignore_ascii_case("py");
        let repaint = Arc::new(repaint);
        let task = runtime.spawn(async move {
            let result = run(action, directory.as_deref(), terminal, &events, &*repaint).await;
            let _ = events.send(Event::Finished(result)).await;
            repaint();
        });
        Self {
            output,
            screen,
            observing,
            task,
        }
    }

    pub fn observe(&self, data: &[u8]) -> bool {
        !self.observing || self.screen.is_closed() || self.screen.try_send(data.to_vec()).is_ok()
    }

    pub fn try_event(&mut self) -> Option<Event> {
        self.output.try_recv().ok()
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn run(
    action: LocalAction,
    directory: Option<&Path>,
    terminal: mpsc::Receiver<Vec<u8>>,
    events: &mpsc::Sender<Event>,
    repaint: &(dyn Fn() + Send + Sync),
) -> Result<()> {
    action.validate()?;
    let path = resolve(&action, directory)?;
    if action.kind == Kind::Program {
        Command::new(&path)
            .args(&action.args)
            .spawn()
            .with_context(|| format!("启动程序失败：{}", path.display()))?;
        return Ok(());
    }
    match extension(&path).to_ascii_lowercase().as_str() {
        "py" => {
            let child = python(&path, &action.args)?;
            run_python(child, terminal, events, repaint).await
        }
        "vbs" | "js" if cfg!(windows) => {
            let mut command = Command::new("cscript.exe");
            command.arg("//nologo").arg(path).args(action.args);
            wait_script(command).await
        }
        "ps1" => {
            let mut command = Command::new(if cfg!(windows) {
                "powershell.exe"
            } else {
                "pwsh"
            });
            command
                .args(["-NoProfile", "-File"])
                .arg(path)
                .args(action.args);
            wait_script(command).await
        }
        "sh" if !cfg!(windows) => {
            let mut command = Command::new("sh");
            command.arg(path).args(action.args);
            wait_script(command).await
        }
        ext => anyhow::bail!("当前平台没有扩展名为 .{ext} 的脚本运行方式"),
    }
}

fn resolve(action: &LocalAction, directory: Option<&Path>) -> Result<PathBuf> {
    let requested = &action.path;
    let path = if requested.is_absolute() {
        requested.clone()
    } else if let Some(directory) = directory {
        let candidate = directory.join(requested);
        if candidate.is_file() || action.kind == Kind::Script || requested.components().count() > 1
        {
            candidate
        } else {
            requested.clone()
        }
    } else {
        requested.clone()
    };
    if action.kind == Kind::Script {
        let path = path
            .canonicalize()
            .with_context(|| format!("找不到脚本：{}", path.display()))?;
        ensure!(path.is_file(), "脚本路径需要指向文件");
        return Ok(path);
    }
    Ok(path)
}

fn extension(path: &Path) -> &str {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
}

async fn wait_script(mut command: Command) -> Result<()> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let status = command.status().await.context("无法启动脚本解释器")?;
    ensure!(status.success(), "脚本退出状态 {status}");
    Ok(())
}

fn python(path: &Path, args: &[String]) -> Result<Child> {
    let candidates: Vec<(PathBuf, bool)> = if cfg!(windows) {
        let bundled = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                exe.parent()
                    .map(|folder| folder.join("script-runtime/python/python.exe"))
            })
            .filter(|exe| exe.is_file());
        bundled
            .into_iter()
            .map(|exe| (exe, false))
            .chain([
                (PathBuf::from("py.exe"), true),
                (PathBuf::from("python.exe"), false),
            ])
            .collect()
    } else {
        vec![
            (PathBuf::from("python3"), false),
            (PathBuf::from("python"), false),
        ]
    };
    for (executable, launcher) in candidates {
        let mut command = Command::new(executable);
        if launcher {
            command.arg("-3");
        }
        command
            .args(["-u", "-c", SCRIPT])
            .arg(path)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("无法启动 Python"),
        }
    }
    anyhow::bail!("没有找到 Python 3 解释器")
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum Message {
    Send(String),
    Error(String),
    Done(()),
}

async fn run_python(
    mut child: Child,
    mut terminal: mpsc::Receiver<Vec<u8>>,
    events: &mpsc::Sender<Event>,
    repaint: &(dyn Fn() + Send + Sync),
) -> Result<()> {
    let mut incoming = child.stdin.take().context("Python 输入管道缺失")?;
    let mut requests = BufReader::new(child.stdout.take().context("Python 输出管道缺失")?).lines();
    loop {
        tokio::select! {
            next = requests.next_line() => match next? {
                Some(line) => {
                    ensure!(line.len() <= MAX_MESSAGE, "脚本请求超过允许的长度");
                    match serde_json::from_str::<Message>(&line).context("无法解析脚本请求")? {
                        Message::Send(data) => {
                            ensure!(data.len() <= MAX_MESSAGE, "脚本发送内容过长");
                            events.send(Event::Send(data)).await.context("终端已关闭")?;
                            repaint();
                        }
                        Message::Error(error) => anyhow::bail!("Python 脚本执行失败：{error}"),
                        Message::Done(()) => break,
                    }
                }
                None => break,
            },
            data = terminal.recv() => {
                let Some(data) = data else { break };
                let message = STANDARD.encode(data);
                if incoming.write_all(message.as_bytes()).await.is_err() || incoming.write_all(b"\n").await.is_err() { break; }
            }
        }
    }
    drop(incoming);
    let status = child.wait().await?;
    ensure!(status.success(), "Python 脚本退出状态 {status}");
    Ok(())
}

use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use tomato_native_usb::{WORKER_SWITCH, WorkerProcess};
use uuid::Uuid;

const FRAME_LIMIT: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
struct Worker {
    port: u16,
    token: Uuid,
    request: Request,
}

#[derive(Serialize, Deserialize)]
enum Event {
    Progress {
        completed: u64,
        total: u64,
        stage: Option<String>,
    },
    Finished(Result<String, String>),
}

pub(super) fn write(request: Request, control: &Control) -> Result<String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let worker = Worker {
        port: listener.local_addr()?.port(),
        token: Uuid::new_v4(),
        request,
    };
    let encoded = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&worker)?);
    ensure!(encoded.len() < FRAME_LIMIT, "镜像或设备路径过长");
    control.log("等待 Windows 管理员授权…");
    let process = WorkerProcess::launch(&encoded)?;
    let stream = accept(&listener, &process, worker.token, control)?;
    stream.set_read_timeout(Some(Duration::from_millis(150)))?;
    let mut reader = BufReader::new(stream);
    reader.get_mut().write_all(b"Y")?;
    let mut pending = Vec::new();
    let mut stage = None;
    let mut previous_total = 0;
    let mut previous_completed = 0;
    let mut cancel_sent = false;
    loop {
        if control.cancelled() && !cancel_sent {
            let _ = reader.get_ref().shutdown(Shutdown::Write);
            cancel_sent = true;
        }
        let available = FRAME_LIMIT - pending.len();
        ensure!(available > 0, "刻录进度消息过长");
        match (&mut reader)
            .take(available as u64)
            .read_until(b'\n', &mut pending)
        {
            Ok(0) => anyhow::bail!("刻录进程已退出，未能确认写入完成"),
            Ok(_) if pending.ends_with(b"\n") => {
                match serde_json::from_slice(&pending)? {
                    Event::Progress {
                        completed,
                        total,
                        stage: update,
                    } => {
                        if total != previous_total || completed < previous_completed {
                            control.start(total);
                        }
                        control.records(completed);
                        if stage != update {
                            if let Some(text) = &update {
                                control.log(text);
                            }
                            stage = update;
                        }
                        previous_total = total;
                        previous_completed = completed;
                    }
                    Event::Finished(result) => return result.map_err(anyhow::Error::msg),
                }
                pending.clear();
            }
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error).context("无法读取刻录进度"),
        }
    }
}

fn accept(
    listener: &TcpListener,
    process: &WorkerProcess,
    token: Uuid,
    control: &Control,
) -> Result<TcpStream> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        control.check()?;
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_read_timeout(Some(Duration::from_millis(500)))?;
                let mut received = [0; 16];
                if stream.read_exact(&mut received).is_ok() && received == *token.as_bytes() {
                    return Ok(stream);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                ensure!(!process.exited()?, "管理员刻录进程未能启动");
                thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(error.into()),
        }
        ensure!(Instant::now() < deadline, "连接管理员刻录进程超时");
    }
}

pub(crate) fn worker_entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.to_str() != Some(WORKER_SWITCH) {
        return None;
    }
    let result = args
        .next()
        .and_then(|value| value.into_string().ok())
        .context("缺少刻录请求")
        .and_then(|encoded| {
            Ok(serde_json::from_slice::<Worker>(
                &URL_SAFE_NO_PAD.decode(encoded)?,
            )?)
        })
        .and_then(serve);
    Some(i32::from(result.is_err()))
}

fn serve(worker: Worker) -> Result<()> {
    let mut stream = TcpStream::connect_timeout(
        &(Ipv4Addr::LOCALHOST, worker.port).into(),
        Duration::from_secs(5),
    )?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(worker.token.as_bytes())?;
    let mut reply = [0];
    stream.read_exact(&mut reply)?;
    ensure!(reply == *b"Y", "刻录请求已取消");
    stream.set_read_timeout(None)?;

    let control = Control::default();
    let mut listener = stream.try_clone()?;
    let cancel = control.clone();
    thread::spawn(move || {
        let _ = listener.read(&mut [0]);
        cancel.cancel();
    });
    let done = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        let observer = scope.spawn(|| {
            let mut previous = None;
            while !done.load(Ordering::Acquire) {
                let progress = control.read(|p| (p.records, p.total, p.logs.back().cloned()));
                if let Some((completed, total, stage)) = progress.clone()
                    && progress != previous
                {
                    if send(
                        &mut stream,
                        Event::Progress {
                            completed,
                            total,
                            stage,
                        },
                    )
                    .is_err()
                    {
                        control.cancel();
                        break;
                    }
                    previous = progress;
                }
                thread::park_timeout(Duration::from_millis(100));
            }
        });
        let result = write_local(&worker.request, &control);
        done.store(true, Ordering::Release);
        observer.thread().unpark();
        let _ = observer.join();
        result
    });
    send(
        &mut stream,
        Event::Finished(result.map_err(|error| format!("{error:#}"))),
    )
}

fn send(stream: &mut TcpStream, event: Event) -> Result<()> {
    let mut frame = serde_json::to_vec(&event)?;
    ensure!(frame.len() < FRAME_LIMIT, "刻录进度消息过长");
    frame.push(b'\n');
    stream.write_all(&frame)?;
    Ok(())
}

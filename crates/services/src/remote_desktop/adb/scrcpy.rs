//! Version-pinned scrcpy over device-local abstract sockets.
mod focused_paste;
mod input;
mod video;
use super::*;
use crate::remote_desktop::YuvFrame;
use tokio::io::AsyncWrite;
const SERVER: &[u8] = include_bytes!("../../../assets/adb/scrcpy-server-v3.3.4.jar");
const VERSION: &str = "3.3.4";
static ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static FINISHED: tokio::sync::Notify = tokio::sync::Notify::const_new();
struct Complete;
impl Drop for Complete {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        FINISHED.notify_waiters();
    }
}
pub(in crate::remote_desktop) async fn wait_cleanup() {
    loop {
        let notified = FINISHED.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if ACTIVE.load(std::sync::atomic::Ordering::Acquire) == 0 {
            return;
        }
        notified.await;
    }
}
struct Cleanup {
    transport: native::Transport,
    remote: String,
}
impl Cleanup {
    fn new(transport: &native::Transport, remote: String) -> Self {
        ACTIVE.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self {
            transport: transport.clone(),
            remote,
        }
    }
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        let complete = Complete;
        let (transport, remote) = (self.transport.clone(), self.remote.clone());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _complete = complete;
                let _ = timeout(Duration::from_secs(5), async {
                    if let Ok(mut stream) = transport.open(&format!("exec:rm -f {remote}")).await {
                        let _ = tokio::io::copy(&mut stream, &mut tokio::io::sink()).await;
                    }
                })
                .await;
            });
        }
    }
}
pub(super) struct Session {
    video: Option<DuplexStream>,
    control: DuplexStream,
    clipboard: ClipboardRoute,
    _server: vnc::Worker,
    _cleanup: Cleanup,
}

enum ClipboardRoute {
    Key,
    Focused(native::Transport),
    Unavailable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AndroidUser {
    Default,
    Shell,
    RestrictedRoot,
}

pub(super) async fn android_user(transport: &native::Transport) -> AndroidUser {
    async fn is_uid(transport: &native::Transport, service: &str, expected: &str) -> bool {
        let result = timeout(Duration::from_secs(2), async {
            let mut text = String::new();
            transport
                .open(service)
                .await?
                .take(32)
                .read_to_string(&mut text)
                .await?;
            Ok::<_, anyhow::Error>(text)
        })
        .await;
        matches!(result, Ok(Ok(value)) if value.trim() == expected)
    }
    if !is_uid(transport, "exec:id -u", "0").await {
        return AndroidUser::Default;
    }
    // Android validates the actual calling UID for com.android.shell clipboard
    // operations. On root adbd builds, start scrcpy with the real shell UID.
    if is_uid(transport, "exec:su shell id -u", "2000").await {
        AndroidUser::Shell
    } else {
        AndroidUser::RestrictedRoot
    }
}

impl Session {
    pub(super) async fn open(c: &Connection, transport: &native::Transport) -> Result<Self> {
        Self::start(transport, Some(c), android_user(transport).await).await
    }

    pub(super) async fn clipboard(
        transport: &native::Transport,
        user: AndroidUser,
    ) -> Result<Self> {
        Self::start(transport, None, user).await
    }

    async fn start(
        transport: &native::Transport,
        video: Option<&Connection>,
        user: AndroidUser,
    ) -> Result<Self> {
        if video.is_none() && user == AndroidUser::RestrictedRoot {
            anyhow::bail!(input::CLIPBOARD_PERMISSION);
        }
        let digest = ring::digest::digest(&ring::digest::SHA256, SERVER);
        let actual = digest
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        ensure!(
            actual == "8588238c9a5a00aa542906b6ec7e6d5541d9ffb9b5d0f6e1bc0e365e2303079e",
            "内置 scrcpy 服务校验失败"
        );
        let id = uuid::Uuid::new_v4();
        let scid = u32::from_be_bytes(id.as_bytes()[..4].try_into()?) & 0x7fff_ffff;
        let remote = format!("/data/local/tmp/tomato-{}.jar", id.simple());
        let socket = format!("localabstract:scrcpy_{scid:08x}");
        let cleanup = Cleanup::new(transport, remote.clone());
        let mut arguments = vec![
            format!("CLASSPATH={remote}"),
            "app_process".into(),
            "/".into(),
            "com.genymobile.scrcpy.Server".into(),
            VERSION.into(),
            format!("scid={scid:x}"),
            "tunnel_forward=true".into(),
            format!("video={}", video.is_some()),
            "audio=false".into(),
            "control=true".into(),
            "send_device_meta=false".into(),
            "send_dummy_byte=true".into(),
            "clipboard_autosync=false".into(),
            "power_on=false".into(),
            "cleanup=false".into(),
            "log_level=warn".into(),
        ];
        if let Some(connection) = video {
            let (max_size, bitrate) = super::quality::VideoQuality::encoder_settings(connection);
            arguments.extend([
                "video_codec=h264".into(),
                format!("max_size={max_size}"),
                format!("video_bit_rate={bitrate}"),
                "max_fps=60".into(),
                "video_codec_options=i-frame-interval=1".into(),
                "send_codec_meta=true".into(),
                "send_frame_meta=true".into(),
            ]);
        }
        let (first, server) =
            open_first_channel(transport, &remote, &socket, &arguments, user).await?;
        let (video, control) = if video.is_some() {
            let mut video = first;
            let control = transport.open(&socket).await?;
            timeout(Duration::from_secs(5), async {
                let codec = video.read_u32().await?;
                ensure!(
                    codec == u32::from_be_bytes(*b"h264"),
                    "设备没有返回 H.264 视频"
                );
                video::dimensions(video.read_u32().await?, video.read_u32().await?)?;
                Ok::<_, anyhow::Error>(())
            })
            .await
            .context("scrcpy 初始化视频超时")??;
            (Some(video), control)
        } else {
            (None, first)
        };
        Ok(Self {
            video,
            control,
            clipboard: match user {
                AndroidUser::Default => ClipboardRoute::Key,
                AndroidUser::Shell => ClipboardRoute::Focused(transport.clone()),
                AndroidUser::RestrictedRoot => ClipboardRoute::Unavailable,
            },
            _server: server,
            _cleanup: cleanup,
        })
    }

    pub(super) async fn paste(&mut self, text: &str) -> Result<&'static str> {
        input::paste(&mut self.control, text, 1, &self.clipboard).await
    }
    pub(super) async fn run(
        self,
        inputs: &mut super::pool::Inputs,
        shared: &Arc<Mutex<Shared>>,
        notifier: &Notifier,
    ) -> Result<()> {
        let Self {
            video,
            control,
            clipboard,
            _server,
            _cleanup,
        } = self;
        let video = video.context("scrcpy 视频通道缺失")?;
        let queue = Arc::new(video::Queue::default());
        let _stop = video::Stop(queue.clone());
        let (decoder_queue, state, repaint) = (queue.clone(), shared.clone(), notifier.clone());
        let mut decode =
            tokio::task::spawn_blocking(move || video::decode(decoder_queue, state, repaint));
        let result = tokio::select! {
            result = video::receive(video, queue.clone()) => result,
            result = input::run(control, inputs, shared, notifier, &clipboard) => result,
            result = &mut decode => return result.context("ADB 视频解码线程退出")?,
        };
        queue.close();
        decode.await.context("ADB 视频解码线程退出")??;
        result
    }
}
async fn open_first_channel(
    transport: &native::Transport,
    remote: &str,
    socket: &str,
    arguments: &[String],
    user: AndroidUser,
) -> Result<(DuplexStream, vnc::Worker)> {
    transport.push(remote, SERVER).await?;
    let prefix = if user == AndroidUser::Shell {
        "su shell env "
    } else {
        ""
    };
    let mut output = transport
        .open(&format!("exec:{prefix}{}", arguments.join(" ")))
        .await?;
    let output = vnc::Worker(tokio::spawn(async move {
        let _ = tokio::io::copy(&mut output, &mut tokio::io::sink()).await;
    }));
    let first = timeout(Duration::from_secs(8), async {
        loop {
            if output.0.is_finished() {
                anyhow::bail!("scrcpy 服务提前退出");
            }
            match transport.open(socket).await {
                Ok(mut stream) => {
                    ensure!(stream.read_u8().await? == 0, "scrcpy 握手无效");
                    return Ok::<_, anyhow::Error>(stream);
                }
                Err(error)
                    if matches!(
                        error.downcast_ref(),
                        Some(native::ChannelError::ChannelClosed)
                    ) =>
                {
                    tokio::time::sleep(Duration::from_millis(40)).await
                }
                Err(error) => return Err(error),
            }
        }
    })
    .await
    .context("scrcpy 启动超时")??;
    Ok((first, output))
}

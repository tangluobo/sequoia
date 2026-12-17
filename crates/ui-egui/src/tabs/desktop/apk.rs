use super::Window;
use egui::{Color32, Context, Id, Rect, Ui, ViewportId};
use std::path::Path;
use tokio::sync::mpsc;
use tomato_services::{
    commands::{Command, CommandHandler, Engine},
    remote_desktop::DesktopSession,
};

pub(crate) enum Source {
    Picker,
    Drop(egui::DroppedFileHandle),
}

enum Feedback {
    Picking,
    Installing(String),
    Installed(String),
    Failed(String),
}

enum Update {
    Installing(String),
    Finished(Option<Result<String, String>>),
}

struct Job {
    task: tokio::task::AbortHandle,
    updates: mpsc::Receiver<Update>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub(crate) struct Install {
    job: Option<Job>,
    feedback: Option<Feedback>,
}

impl Install {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(crate) fn start(
        &mut self,
        ctx: &Context,
        id: &str,
        session: Option<&DesktopSession>,
        source: Source,
    ) {
        if self.busy() {
            return;
        }
        let Some((target, runtime)) = session.and_then(DesktopSession::adb_install_target) else {
            self.feedback = Some(Feedback::Failed("请先连接 Android 设备".into()));
            return;
        };
        self.feedback = Some(match &source {
            Source::Picker => Feedback::Picking,
            Source::Drop(file) => Feedback::Installing(filename(file.path())),
        });
        let ctx = ctx.clone();
        let detached = Window::viewport_id(id);
        let (update, updates) = mpsc::channel(2);
        let task = runtime.spawn(async move {
            let repaint = || {
                let viewport = ctx.input(|input| {
                    if input.raw.viewports.contains_key(&detached) {
                        detached
                    } else {
                        ViewportId::ROOT
                    }
                });
                ctx.request_repaint_of(viewport);
            };
            let path = match &source {
                Source::Picker => rfd::AsyncFileDialog::new()
                    .set_title("选择要远程安装的 APK")
                    .add_filter("Android 安装包", &["apk"])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_path_buf()),
                Source::Drop(file) => Some(file.path().to_path_buf()),
            };
            let outcome = if let Some(path) = path {
                let name = filename(&path);
                if update.send(Update::Installing(name.clone())).await.is_err() {
                    return;
                }
                repaint();
                let installed = Engine::default()
                    .execute(Command::AdbInstall {
                        target: Some(target),
                        path,
                    })
                    .await;
                Some(
                    installed
                        .map(|_| name)
                        .map_err(|error| format!("{error:#}")),
                )
            } else {
                None
            };
            let _ = update.send(Update::Finished(outcome)).await;
            repaint();
        });
        self.job = Some(Job {
            task: task.abort_handle(),
            updates,
        });
    }

    pub(crate) fn poll(&mut self) {
        let Some(job) = &mut self.job else { return };
        loop {
            match job.updates.try_recv() {
                Ok(Update::Installing(name)) => self.feedback = Some(Feedback::Installing(name)),
                Ok(Update::Finished(outcome)) => {
                    self.feedback = outcome.map(|result| match result {
                        Ok(name) => Feedback::Installed(name),
                        Err(error) => Feedback::Failed(error),
                    });
                    break;
                }
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.feedback = Some(Feedback::Failed("安装任务已结束".into()));
                    break;
                }
                Err(mpsc::error::TryRecvError::Empty) => return,
            }
        }
        self.job = None;
    }

    pub(crate) fn receive_drop(
        &mut self,
        ui: &Ui,
        id: &str,
        bounds: Rect,
        session: Option<&DesktopSession>,
    ) {
        let ctx = ui.ctx();
        let viewport = ctx.viewport_id();
        if !ui.is_enabled()
            || (viewport != Window::viewport_id(id)
                && ui
                    .input(|input| input.pointer.interact_pos())
                    .is_none_or(|point| {
                        !bounds.contains(point)
                            || ctx
                                .layer_id_at(point)
                                .is_some_and(|layer| layer != ui.layer_id())
                    }))
        {
            return;
        }
        let files = ui.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
        if files.is_empty() {
            return;
        }
        // A discarded egui layout pass can replay the same OS drop.
        let key = Id::new(("adb-apk-drop", viewport));
        let frame = ctx.cumulative_frame_nr();
        if ctx.data(|data| data.get_temp::<u64>(key)) == Some(frame) {
            return;
        }
        ctx.data_mut(|data| data.insert_temp(key, frame));
        if self.busy() {
            return;
        }
        if let [file] = files.as_slice()
            && file
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("apk"))
        {
            self.start(ctx, id, session, Source::Drop(file.clone()));
        } else {
            self.feedback = Some(Feedback::Failed("请一次拖入一个 .apk 文件".into()));
        }
    }

    pub(crate) fn feedback_text(&self) -> Option<(String, bool)> {
        Some(match self.feedback.as_ref()? {
            Feedback::Picking => ("请选择 APK…".into(), false),
            Feedback::Installing(name) => (format!("正在安装 {name}…"), false),
            Feedback::Installed(name) => (format!("已安装 {name}"), false),
            Feedback::Failed(error) => (error.clone(), true),
        })
    }

    pub(crate) fn show_feedback(&self, ui: &mut Ui) {
        let Some((text, error)) = self.feedback_text() else {
            return;
        };
        let mut label = egui::RichText::new(&text).size(12.);
        if error {
            label = label.color(Color32::DARK_RED);
        }
        ui.add(egui::Label::new(label).truncate())
            .on_hover_text(text);
    }
}

fn filename(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| "APK".into(), |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::PathBuf, sync::Arc};

    #[derive(Debug)]
    struct LocalFile(PathBuf);

    impl egui::DroppedFile for LocalFile {
        fn path(&self) -> &Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            panic!("APK drops must be streamed from disk by the worker")
        }
    }

    #[test]
    fn detached_adb_window_accepts_a_local_apk_drop_without_pointer_input() {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        let id = "apk-drop";
        let viewport_id = Window::viewport_id(id);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(ui.ctx().show_viewport_app(viewport_id, Default::default()));
        });
        output.textures_delta.clear();

        let mut input = egui::RawInput {
            viewport_id,
            dropped_files: vec![Arc::new(LocalFile("测试.APK".into()))],
            ..Default::default()
        };
        input.viewports.insert(
            viewport_id,
            egui::ViewportInfo {
                parent: Some(ViewportId::ROOT),
                ..Default::default()
            },
        );
        let mut install = Install::default();
        let mut output = ctx.run_ui(input, |ui| {
            assert!(ui.input(|input| input.pointer.interact_pos().is_none()));
            install.receive_drop(ui, "other-adb", ui.max_rect(), None);
            assert!(ui.input(|input| !input.raw.dropped_files.is_empty()));
            install.receive_drop(ui, id, ui.max_rect(), None);
            assert!(ui.input(|input| input.raw.dropped_files.is_empty()));
        });
        output.textures_delta.clear();
        assert!(
            matches!(install.feedback, Some(Feedback::Failed(ref message)) if message == "请先连接 Android 设备")
        );
    }
}

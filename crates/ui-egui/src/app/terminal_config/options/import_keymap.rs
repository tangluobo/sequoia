use std::{io::Read, sync::mpsc};
use tomato_core::ssh_terminal::keymap::{self, Imported, Keymap, MAX_FILE_BYTES};

#[derive(Default)]
pub(crate) struct KeymapImport {
    pending: Option<mpsc::Receiver<anyhow::Result<Option<Imported>>>>,
    message: Option<(String, bool)>,
}

impl KeymapImport {
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        map: &mut Option<Keymap>,
        allow_local_key_actions: &mut bool,
        runtime: Option<&tokio::runtime::Runtime>,
    ) {
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(result) => {
                    self.pending = None;
                    match result {
                        Ok(Some(imported)) => {
                            let lines = imported
                                .skipped_lines
                                .iter()
                                .take(6)
                                .map(usize::to_string)
                                .collect::<Vec<_>>()
                                .join(", ");
                            self.message = (!lines.is_empty()).then(|| {
                                (
                                    format!("已跳过无法使用的动作或按键，见文件行 {lines}。"),
                                    false,
                                )
                            });
                            *map = Some(imported.map);
                            *allow_local_key_actions = false;
                        }
                        Ok(None) => {}
                        Err(error) => self.message = Some((format!("{error:#}"), true)),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.message = Some(("键盘映射导入任务已结束".into(), true));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(runtime) = runtime
                && ui
                    .add_enabled(
                        self.pending.is_none(),
                        egui::Button::new("导入 SecureCRT .key"),
                    )
                    .clicked()
            {
                let (tx, rx) = mpsc::channel();
                self.pending = Some(rx);
                self.message = None;
                let context = ui.ctx().clone();
                runtime.spawn(async move {
                    let file = rfd::AsyncFileDialog::new()
                        .set_title("选择 SecureCRT 键盘映射")
                        .add_filter("SecureCRT 键盘映射", &["key"])
                        .pick_file()
                        .await;
                    let result = if let Some(file) = file {
                        let name = file.file_name();
                        let path = file.path().to_path_buf();
                        tokio::task::spawn_blocking(move || {
                            let mut bytes = Vec::new();
                            std::fs::File::open(&path)?
                                .take((MAX_FILE_BYTES + 1) as u64)
                                .read_to_end(&mut bytes)?;
                            let mut imported = keymap::import(name, &bytes)?;
                            imported.map.directory =
                                path.parent().map(std::path::Path::to_path_buf);
                            Ok(Some(imported))
                        })
                        .await
                        .unwrap_or_else(|error| Err(error.into()))
                    } else {
                        Ok(None)
                    };
                    let _ = tx.send(result);
                    context.request_repaint();
                });
            }
            if let Some(current) = map.as_ref() {
                ui.label(format!(
                    "{} · {} 条映射",
                    current.name,
                    current.bindings.len()
                ));
                if ui.button("移除映射文件").clicked() {
                    *map = None;
                    self.message = None;
                }
            }
        });
        if let Some((message, error)) = &self.message {
            if *error {
                ui.colored_label(egui::Color32::RED, message);
            } else {
                ui.label(message);
            }
        }
    }
}

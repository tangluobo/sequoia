use super::*;
use renewal::{Deployment, Operation};
use tomato_core::Connection;

pub(super) fn render(
    ctx: &egui::Context,
    tab_id: &str,
    dns_id: &str,
    view: &mut State,
    catalog: &[Connection],
    busy: bool,
) -> Option<Command> {
    let dialog = view.settings.as_mut()?;
    let profile = view.ddns_path.with_file_name("connections.json");
    let domain = dialog.domain.clone();
    let make_command = |action, control| Command::CertificateSettings {
        profile: profile.clone(),
        dns_id: dns_id.into(),
        domain: domain.clone(),
        action,
        control,
    };
    let mut open = true;
    let mut close = false;
    let mut operation = None;
    let hosts = hosts(catalog);
    let mut notification = Ok(notifications::Prepared::default());
    crate::native_dialog::Window::non_modal("证书管理")
        .id(egui::Id::new(("certificate-settings", tab_id)))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(540.)
        .show(ctx, |ui| {
            ui.label(RichText::new(&domain).strong());
            if let Some(status) = &dialog.status {
                ui.label(status);
                if let Some(reason) = &dialog.deployment_error {
                    ui.add(
                        egui::Label::new(
                            RichText::new(reason).color(Color32::from_rgb(170, 53, 45)),
                        )
                        .wrap()
                        .selectable(true),
                    );
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height((ctx.content_rect().height() - 170.).max(96.))
                    .show(ui, |ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            egui::Grid::new("certificate-settings-fields")
                                .spacing([12., 9.])
                                .show(ui, |ui| {
                                    ui.label("证书续期");
                                    ui.checkbox(&mut dialog.auto_renew, "自动续期");
                                    ui.end_row();
                                    ui.label("");
                                    ui.add_sized(
                                        [330., 30.],
                                        egui::Label::new(
                                            "启动时及运行期间每小时检查，到期前 72 小时续期。",
                                        )
                                        .wrap(),
                                    );
                                    ui.end_row();
                                    deployment_fields(
                                        ui,
                                        &mut dialog.deploy,
                                        &mut dialog.deployment,
                                        &hosts,
                                        &domain,
                                    );
                                    notifications::fields(ui, &mut dialog.notification);
                                });
                        })
                    });
                notification = notifications::prepare(&dialog.notification);
                let invalid = if dialog.deploy {
                    deployment_error(&dialog.deployment, &hosts)
                } else {
                    None
                };
                if let Some(reason) =
                    invalid.or_else(|| notification.as_ref().err().map(String::as_str))
                {
                    ui.label(reason);
                }
                if let Some(progress) = view.control.as_ref().and_then(|control| {
                    control
                        .read(|progress| progress.logs.back().cloned())
                        .flatten()
                }) {
                    ui.label(progress);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let ready = !busy && invalid.is_none() && notification.is_ok();
                    if ui
                        .add_enabled(ready, egui::Button::new("保存设置"))
                        .clicked()
                    {
                        operation = Some(Operation::Save);
                    }
                    if dialog.deploy {
                        let (label, action) = if dialog.can_retry_deployment {
                            ("立即部署", Operation::PublishPending)
                        } else {
                            ("重新签发并部署", Operation::RenewAndPublish)
                        };
                        if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                            operation = Some(action);
                        }
                    }
                    close |= ui.add_enabled(!busy, egui::Button::new("关闭")).clicked();
                });
            } else if busy || dialog.loading {
                ui.spinner();
                ui.label("正在读取证书设置…");
            }
            if let Some(error) = &dialog.error {
                ui.colored_label(Color32::from_rgb(170, 53, 45), error);
                if dialog.status.is_none() {
                    close |= ui.button("关闭").clicked();
                }
            }
        });
    if (close || !open) && !busy {
        view.settings = None;
        return None;
    }
    if !busy && std::mem::take(&mut dialog.loading) {
        return Some(make_command(renewal::Action::Load, None));
    }
    let operation = operation?;
    let notification = notification.ok()?;
    dialog.error = None;
    let context = ctx.clone();
    let control = tomato_services::backup::Control::new(move || context.request_repaint());
    view.control = Some(control.clone());
    Some(make_command(
        renewal::Action::Update {
            options: Box::new(renewal::Options {
                auto_renew: dialog.auto_renew,
                deployment: dialog.deploy.then(|| dialog.deployment.clone()),
                webhook: None,
                notification: notification.target,
                message_template: notification.message_template,
            }),
            keep_webhook: notification.retained_provider.is_some(),
            expected_webhook_provider: notification.retained_provider,
            signing_change: notification.signing_change,
            operation,
        },
        Some(control),
    ))
}

pub(super) fn hosts(catalog: &[Connection]) -> Vec<&Connection> {
    catalog
        .iter()
        .filter(|c| matches!(c.kind(), "SSH" | "SFTP"))
        .collect()
}

pub(super) fn deployment_fields(
    ui: &mut egui::Ui,
    enabled: &mut bool,
    deployment: &mut Deployment,
    hosts: &[&Connection],
    domain: &str,
) {
    ui.label("证书部署");
    let toggle = ui.checkbox(enabled, "启用 SSH 部署");
    ui.end_row();
    if !*enabled {
        return;
    }
    let host_label = ui.label("SSH 主机");
    if toggle.changed() {
        host_label.scroll_to_me(None);
    }
    egui::ComboBox::from_id_salt("certificate-ssh")
        .width(318.)
        .selected_text(
            hosts
                .iter()
                .find(|c| c.id == deployment.ssh_id)
                .map_or("请选择 SSH 主机", |c| c.name.as_str()),
        )
        .show_ui(ui, |ui| {
            for c in hosts {
                ui.selectable_value(&mut deployment.ssh_id, c.id.clone(), &c.name);
            }
        });
    ui.end_row();
    ui.label("远程目录");
    ui.add_sized(
        [330., 24.],
        TextEdit::singleline(&mut deployment.directory)
            .hint_text("例如 /etc/nginx/certs/example.com"),
    );
    ui.end_row();
    ui.label("部署后命令");
    ui.add_sized(
        [330., 24.],
        TextEdit::singleline(&mut deployment.reload_command).hint_text("留空时只发布文件"),
    );
    ui.end_row();
    if let Ok([certificate, private_key]) =
        tomato_services::cloud::certificate::deployment_filenames(domain)
    {
        ui.label("部署文件");
        ui.add_sized(
            [330., 30.],
            egui::Label::new(format!("{certificate}\n{private_key}")).wrap(),
        );
        ui.end_row();
    }
}

pub(super) fn deployment_error(
    deployment: &Deployment,
    hosts: &[&Connection],
) -> Option<&'static str> {
    if !hosts.iter().any(|c| c.id == deployment.ssh_id) {
        Some("请选择保存的 SSH 主机")
    } else if !renewal::valid_directory(&deployment.directory) {
        Some("请填写有效的远程绝对目录")
    } else {
        None
    }
}

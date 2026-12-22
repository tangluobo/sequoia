//! Shared Java SessionConfigDialog, preserving unedited connection fields.
use super::rdp_windows::{global_mode, independent};
use super::*;
use tomato_core::ssh_terminal::{
    APPEARANCE_KEY, Appearance, OPTIONS_KEY, Options, environment, logon,
};
mod layout;
#[cfg(test)]
mod tests;
pub(super) const AI_MODEL_ID: &str = "sshAiModelId";

pub(crate) struct Draft {
    tab: String,
    connection: String,
    name: String,
    scrollback: String,
    file_mode: String,
    mode: String,
    rdp: bool,
    inherited: [bool; 3],
    editor: crate::tabs::text_state::Editor,
    error: Option<String>,
    ssh: Option<SshDraft>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SshPage {
    #[default]
    General,
    Appearance,
    Emulation,
    AntiIdle,
    Keyboard,
    Logon,
    Environment,
    Ai,
}

struct SshDraft {
    page: SshPage,
    inherit_appearance: bool,
    appearance: Appearance,
    options: Options,
    logon: logon::Logon,
    environment: environment::Environment,
    show_environment_values: bool,
    keymap: super::terminal_config::options::KeymapImport,
    ai: super::ssh_commands::Assistant,
}

impl SshDraft {
    fn new(connection: &Connection, global: &SettingsState) -> Self {
        let appearance = Appearance::session_override(connection);
        Self {
            page: SshPage::General,
            inherit_appearance: appearance.is_none(),
            appearance: appearance.unwrap_or_else(|| global.ssh_appearance()),
            options: Options::from_connection(connection),
            logon: logon::Logon::from_connection(connection),
            environment: environment::Environment::from_connection(connection),
            show_environment_values: false,
            keymap: Default::default(),
            ai: super::ssh_commands::Assistant::new(connection.text(AI_MODEL_ID).into()),
        }
    }

    fn page(&mut self, ui: &mut Ui, app: &TomatoApp) {
        use super::terminal_config::options;
        let global = &app.settings;
        match self.page {
            SshPage::Appearance => {
                if ui
                    .checkbox(&mut self.inherit_appearance, "使用全局配色与光标")
                    .changed()
                {
                    self.appearance = global.ssh_appearance();
                }
                ui.add_enabled_ui(!self.inherit_appearance, |ui| {
                    options::appearance(ui, &mut self.appearance)
                });
            }
            SshPage::Emulation => options::emulation(ui, &mut self.options),
            SshPage::AntiIdle => options::anti_idle(ui, &mut self.options.anti_idle),
            SshPage::Keyboard => {
                self.keymap.show(
                    ui,
                    &mut self.options.imported_keymap,
                    &mut self.options.allow_local_key_actions,
                    app.runtime.as_ref(),
                );
                ui.separator();
                options::keyboard(ui, &mut self.options);
            }
            SshPage::Logon => options::logon(ui, &mut self.logon),
            SshPage::Environment => {
                options::environment(ui, &mut self.environment, &mut self.show_environment_values)
            }
            SshPage::Ai => self.ai.show(ui, app, "在当前 SSH 会话执行", true),
            SshPage::General => {}
        }
    }
}
impl TomatoApp {
    pub(in crate::app) fn close_session_dialog(&mut self, id: &str) {
        if self
            .session_config
            .as_ref()
            .is_some_and(|draft| draft.tab == id)
            && let Some(draft) = self.session_config.take()
        {
            draft.editor.release(&self.context);
            self.context.send_viewport_cmd_to(
                egui::ViewportId::from_hash_of(("rdp-session", &draft.tab)),
                egui::ViewportCommand::Close,
            );
        }
    }
    pub(super) fn open_session_config(&mut self, id: &str) {
        let Some(Tab {
            panel: Panel::NativeDesktop { connection, .. } | Panel::Terminal { connection, .. },
            ..
        }) = self.tabs.iter().find(|tab| tab.id == id)
        else {
            return;
        };
        if let Some(old) = self.session_config.take() {
            old.editor.release(&self.context);
        }
        self.session_config = Some(Draft {
            tab: id.into(),
            connection: connection.id.clone(),
            name: connection.name.clone(),
            scrollback: connection
                .options
                .get("scrollbackLines")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(self.settings.scrollback_lines as i64)
                .to_string(),
            file_mode: connection
                .options
                .get("defaultFileViewMode")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(&self.settings.ssh_default_file_view_mode)
                .into(),
            rdp: connection.kind() == "RDP",
            mode: if independent(connection, &self.settings) {
                "WINDOW"
            } else {
                "TAB"
            }
            .into(),
            inherited: [
                connection
                    .options
                    .get("scrollbackLines")
                    .is_none_or(serde_json::Value::is_null),
                connection
                    .options
                    .get("defaultFileViewMode")
                    .is_none_or(serde_json::Value::is_null),
                tomato_core::java_text::is_blank(connection.text("rdpOpenMode")),
            ],
            editor: Default::default(),
            error: None,
            ssh: (connection.kind() == "SSH").then(|| SshDraft::new(connection, &self.settings)),
        });
    }
    pub(in crate::app) fn session_config_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.session_config.take() else {
            return;
        };
        if draft
            .ssh
            .as_ref()
            .is_some_and(|ssh| ssh.page == SshPage::Ai)
        {
            self.model_catalogs
                .discover(&self.settings, self.runtime.as_ref(), ctx);
        }
        let mut result = None;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of(("rdp-session", &draft.tab)),
            egui::ViewportBuilder::default()
                .with_title(format!("会话配置 - {}", draft.name))
                .with_inner_size(layout::window_size(&draft))
                .with_resizable(false),
            |ui, _| {
                result = layout::show(ui, &mut draft, self);
                if ui.input(|input| {
                    input.viewport().close_requested() || input.key_pressed(egui::Key::Escape)
                }) {
                    result = Some(false);
                }
            },
        );
        if result == Some(false) {
            draft.editor.release(ctx);
            return;
        }
        if let Some(ssh) = &mut draft.ssh
            && let Some(command) = ssh.ai.execution()
        {
            let result = self.send_session_command(&draft.tab, command);
            ssh.ai
                .sent(result.map(|()| "命令已发送，输出见 SSH 终端".into()));
        }
        if result == Some(true) {
            if let Some(ssh) = &draft.ssh
                && let Err(error) = ssh
                    .options
                    .validate()
                    .and_then(|()| ssh.logon.validate())
                    .and_then(|()| ssh.environment.validate())
            {
                draft.error = Some(error.to_string());
                self.session_config = Some(draft);
                return;
            }
            let mut next = self.store.clone();
            if let Some(connection) = next
                .connections
                .iter_mut()
                .find(|c| c.id == draft.connection)
            {
                let values = draft.values(connection);
                for (key, value) in &values {
                    connection.options.insert((*key).into(), value.clone());
                }
                if self.persist_store(next) {
                    for tab in &mut self.tabs {
                        if let Panel::NativeDesktop { connection, .. }
                        | Panel::Terminal { connection, .. } = &mut tab.panel
                            && connection.id == draft.connection
                        {
                            for (key, value) in &values {
                                connection.options.insert((*key).into(), value.clone());
                            }
                            terminal_config::apply(tab, &self.settings);
                        }
                    }
                    draft.editor.release(ctx);
                    return;
                }
                draft.error = self.error.take();
            } else {
                draft.error = Some("连接已被删除，请关闭此对话框。".into());
            }
        }
        self.session_config = Some(draft);
    }
}
impl Draft {
    fn values(&self, connection: &Connection) -> Vec<(&'static str, serde_json::Value)> {
        let value = |index, custom| {
            if self.inherited[index] {
                serde_json::Value::Null
            } else {
                custom
            }
        };
        let mut values = vec![
            (
                "scrollbackLines",
                value(
                    0,
                    self.scrollback
                        .trim()
                        .parse::<i32>()
                        .ok()
                        .map(|n| serde_json::json!(n.max(0)))
                        .unwrap_or_default(),
                ),
            ),
            (
                "defaultFileViewMode",
                value(1, serde_json::json!(self.file_mode)),
            ),
        ];
        if self.rdp {
            values.push(("rdpOpenMode", value(2, serde_json::json!(self.mode))));
        }
        if let Some(ssh) = &self.ssh {
            if ssh.ai.model_id != connection.text(AI_MODEL_ID) {
                values.push((AI_MODEL_ID, serde_json::json!(ssh.ai.model_id)));
            }
            let appearance = (!ssh.inherit_appearance).then_some(ssh.appearance);
            if appearance != Appearance::session_override(connection) {
                values.push((APPEARANCE_KEY, serde_json::json!(appearance)));
            }
            let options = Options::from_connection(connection);
            if ssh.options != options {
                values.push((
                    OPTIONS_KEY,
                    merge_fields(
                        connection,
                        OPTIONS_KEY,
                        serde_json::json!(options),
                        serde_json::json!(ssh.options),
                    ),
                ));
            }
            let logon = logon::Logon::from_connection(connection);
            if ssh.logon != logon {
                values.push((
                    logon::KEY,
                    merge_fields(
                        connection,
                        logon::KEY,
                        serde_json::json!(logon),
                        serde_json::json!(ssh.logon),
                    ),
                ));
            }
            let environment = environment::Environment::from_connection(connection);
            if ssh.environment != environment {
                values.push((
                    environment::KEY,
                    merge_fields(
                        connection,
                        environment::KEY,
                        serde_json::json!(environment),
                        serde_json::json!(ssh.environment),
                    ),
                ));
            }
        }
        values
    }
}

fn merge_fields(
    connection: &Connection,
    key: &str,
    old: serde_json::Value,
    new: serde_json::Value,
) -> serde_json::Value {
    let serde_json::Value::Object(new) = new else {
        return new;
    };
    let mut saved = connection
        .options
        .get(key)
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (name, value) in new {
        if old.get(&name) != Some(&value) {
            saved.insert(name, value);
        }
    }
    serde_json::Value::Object(saved)
}

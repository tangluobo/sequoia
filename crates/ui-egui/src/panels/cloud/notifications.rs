use super::*;
use crate::tabs::cloud::NotificationDraft;
use egui::{
    TextBuffer,
    text::{CCursor, CCursorRange, CharIndex},
};
use renewal::{Notification, SigningChange, SigningKey, WebhookProvider};

pub(super) fn fields(ui: &mut Ui, draft: &mut NotificationDraft) {
    ui.label("证书通知");
    let toggle = ui.checkbox(&mut draft.enabled, "启用通知");
    ui.end_row();
    if !draft.enabled {
        return;
    }
    ui.label("通知类型");
    let previous = draft.provider;
    let selector = egui::ComboBox::from_id_salt("certificate-notification-provider")
        .width(318.)
        .selected_text(previous.map_or("请选择通知类型", WebhookProvider::label))
        .show_ui(ui, |ui| {
            for provider in WebhookProvider::ALL {
                ui.selectable_value(&mut draft.provider, Some(provider), provider.label());
            }
        });
    if toggle.changed() {
        selector.response.scroll_to_me(None);
    }
    ui.end_row();
    let provider_changed = draft.provider != previous;
    if provider_changed {
        draft.address.clear();
        draft.signing_key.clear();
        draft.signing = draft.provider == draft.saved_provider && draft.saved_signing_key;
    }
    let Some(provider) = draft.provider else {
        return;
    };
    let saved = draft.saved_provider == Some(provider);
    ui.label("Webhook 地址");
    let address = ui.add_sized(
        [330., 24.],
        TextEdit::singleline(&mut draft.address)
            .password(true)
            .hint_text(if saved {
                "已保存，填写新地址可替换"
            } else {
                "粘贴群机器人或接收服务的地址"
            }),
    );
    if provider == WebhookProvider::Generic {
        address.on_hover_text("以 POST 发送 JSON 的 text 字段");
    }
    ui.end_row();
    message_field(ui, &mut draft.message_template, provider_changed);
    if provider.supports_signing() {
        ui.label("机器人加签");
        ui.checkbox(&mut draft.signing, "使用加签密钥");
        ui.end_row();
        if draft.signing {
            ui.label("加签密钥");
            let saved_key = saved && draft.address.trim().is_empty() && draft.saved_signing_key;
            ui.add_sized(
                [330., 24.],
                TextEdit::singleline(&mut draft.signing_key)
                    .password(true)
                    .hint_text(if saved_key {
                        "已保存，填写新密钥可替换"
                    } else {
                        "填写群机器人的加签密钥"
                    }),
            );
            ui.end_row();
        }
    }
}

fn message_field(ui: &mut Ui, template: &mut String, reveal: bool) {
    ui.label("消息内容");
    let mut editor = TextEdit::multiline(template)
        .desired_rows(4)
        .desired_width(318.)
        .char_limit(4096)
        .hint_text(renewal::DEFAULT_MESSAGE_TEMPLATE)
        .show(ui);
    if reveal {
        editor.response.scroll_to_me(None);
    }
    ui.end_row();
    ui.label("");
    egui::ComboBox::from_id_salt("certificate-message-variable")
        .selected_text("插入变量")
        .show_ui(ui, |ui| {
            for variable in renewal::MessageVariable::ALL {
                let (key, label) = variable.definition();
                let token = format!("${{{key}}}");
                if ui
                    .selectable_label(false, format!("{label} {token}"))
                    .clicked()
                {
                    let end = CharIndex(template.chars().count());
                    let selection = editor.state.cursor.char_range().map_or(end..end, |range| {
                        let range = range.as_sorted_char_range();
                        range.start.min(end)..range.end.min(end)
                    });
                    template.delete_char_range(selection.clone());
                    let inserted = template.insert_text(&token, selection.start);
                    editor
                        .state
                        .cursor
                        .set_char_range(Some(CCursorRange::one(CCursor::new(
                            selection.start.0 + inserted,
                        ))));
                    editor.state.clone().store(ui.ctx(), editor.response.id);
                    editor.response.request_focus();
                }
            }
        });
    ui.end_row();
}

#[derive(Default)]
pub(super) struct Prepared {
    pub target: Option<Notification>,
    pub retained_provider: Option<WebhookProvider>,
    pub signing_change: SigningChange,
    pub message_template: String,
}

pub(super) fn prepare(draft: &NotificationDraft) -> Result<Prepared, String> {
    if !draft.enabled {
        return Ok(Prepared::default());
    }
    let provider = draft.provider.ok_or("请选择通知类型")?;
    let keep_webhook = draft.saved_provider == Some(provider) && draft.address.trim().is_empty();
    if !keep_webhook && draft.address.trim().is_empty() {
        return Err("请填写 Webhook 地址".into());
    }
    renewal::validate_message_template(&draft.message_template)
        .map_err(|error| error.to_string())?;
    let key = if provider.supports_signing() && draft.signing {
        if keep_webhook && draft.saved_signing_key && draft.signing_key.trim().is_empty() {
            None
        } else {
            Some(SigningKey::new(&draft.signing_key).map_err(|error| error.to_string())?)
        }
    } else {
        None
    };
    let mut prepared = Prepared {
        retained_provider: keep_webhook.then_some(provider),
        message_template: draft.message_template.clone(),
        ..Default::default()
    };
    if keep_webhook {
        prepared.signing_change = if let Some(key) = key {
            SigningChange::Replace(key)
        } else if !draft.signing && draft.saved_signing_key {
            SigningChange::Remove
        } else {
            SigningChange::Keep
        };
    } else {
        prepared.target = Some(
            Notification::new(provider, &draft.address, key).map_err(|error| error.to_string())?,
        );
    }
    Ok(prepared)
}

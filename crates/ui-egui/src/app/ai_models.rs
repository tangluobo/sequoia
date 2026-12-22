use super::*;
use tomato_core::ai_sql::settings::{Profile, Settings};

mod catalogs;
mod list;
mod presets;
pub(super) use catalogs::Catalogs;
use presets::{PRESETS, Preset};

pub(super) fn import_preferences(
    repository: &tomato_core::preferences::PreferencesRepository,
    original: SettingsState,
) -> (SettingsState, Option<String>) {
    let mut migrated = original.clone();
    match Profile::import_legacy_sql(&mut migrated).and_then(|changed| {
        if changed {
            repository.save(&migrated)?;
        }
        Ok(changed)
    }) {
        Ok(true) => (migrated, None),
        Ok(false) => (original, None),
        Err(error) => (original, Some(format!("导入原 AI SQL 模型失败：{error}"))),
    }
}

pub(super) struct Draft {
    profile: Option<Profile>,
    name: String,
    settings: Settings,
    initial_focus: Option<InitialFocus>,
    error: Option<String>,
}

pub(super) enum ProviderDialog {
    Choose,
    Form(Box<Draft>),
}

enum ProviderAction {
    Choose(Option<&'static Preset>),
    Save,
    Cancel,
}

#[derive(Clone, Copy)]
enum InitialFocus {
    Name,
    Key,
}

impl Draft {
    fn new(preset: Option<&Preset>) -> Self {
        let (name, base, model) = preset.map_or(("", "", ""), |p| (p.name, p.base, p.model));
        let mut settings = Settings::read(&SettingsState::default());
        settings.base = base.into();
        settings.model = model.into();
        if preset.is_some() {
            settings.timeout = 120;
        }
        Self {
            profile: None,
            name: name.into(),
            settings,
            initial_focus: Some(if preset.is_some() {
                InitialFocus::Key
            } else {
                InitialFocus::Name
            }),
            error: None,
        }
    }

    fn edit(profile: &Profile) -> Self {
        Self {
            profile: Some(profile.clone()),
            name: profile.name.clone(),
            settings: profile.settings(),
            initial_focus: Some(InitialFocus::Name),
            error: None,
        }
    }

    fn can_save(&self) -> bool {
        let base = self.settings.base.trim().trim_end_matches('/');
        let preset_endpoint = PRESETS
            .iter()
            .any(|p| base == p.base || base.strip_suffix("/chat/completions") == Some(p.base));
        !base.is_empty()
            && !self.name.trim().is_empty()
            && (!preset_endpoint || !self.settings.key.trim().is_empty())
    }

    fn fields(&mut self, ui: &mut Ui) {
        ui.push_id("model-draft-fields", |ui| {
            ui.set_max_width(ui.available_width().min(720.));
            ui.spacing_mut().item_spacing.y = 6.;
            let name = model_field(
                ui,
                "服务商名称",
                TextEdit::singleline(&mut self.name).char_limit(80),
            );
            model_field(
                ui,
                "接口地址",
                TextEdit::singleline(&mut self.settings.base).char_limit(512),
            );
            model_field(
                ui,
                "备用模型 ID（可选）",
                TextEdit::singleline(&mut self.settings.model).char_limit(256),
            );
            let key = model_field(
                ui,
                "API Key",
                TextEdit::singleline(&mut self.settings.key)
                    .password(true)
                    .char_limit(4096),
            );
            if let Some(focus) = self.initial_focus.take() {
                let field = match focus {
                    InitialFocus::Name => name,
                    InitialFocus::Key => key,
                };
                field.request_focus();
                field.scroll_to_me(None);
            }
            ui.horizontal(|ui| {
                ui.label("超时（秒）");
                ui.add_sized(
                    [100., 34.],
                    egui::DragValue::new(&mut self.settings.timeout).range(5..=300),
                );
            });
        });
    }
}

fn model_field(ui: &mut Ui, label: &str, input: TextEdit<'_>) -> egui::Response {
    let label_id = ui.label(label).id;
    let field = ui
        .add(
            input
                .id_salt(label)
                .desired_width(f32::INFINITY)
                .min_size(egui::vec2(0., 40.))
                .margin(egui::Margin::symmetric(12, 8)),
        )
        .labelled_by(label_id);
    if field.gained_focus() {
        field.scroll_to_me(None);
    }
    ui.add_space(4.);
    field
}

pub(super) fn selected(
    settings: &SettingsState,
    catalogs: &Catalogs,
    id: &str,
) -> Option<Settings> {
    let profiles = Profile::read_all(settings);
    let (provider, model) = if id.is_empty() {
        default_model(settings, catalogs, &profiles)
    } else {
        resolve_model(&profiles, catalogs, id)
    }?;
    let mut settings = provider.settings();
    settings.model = model.into();
    settings.configured().then_some(settings)
}

fn default_model<'a>(
    settings: &'a SettingsState,
    catalogs: &'a Catalogs,
    profiles: &'a [Profile],
) -> Option<(&'a Profile, &'a str)> {
    resolve_model(profiles, catalogs, Profile::default_id(settings)).or_else(|| {
        profiles
            .iter()
            .find_map(|profile| fallback_model(profile, catalogs).map(|model| (profile, model)))
    })
}

fn fallback_model<'a>(profile: &'a Profile, catalogs: &'a Catalogs) -> Option<&'a str> {
    if profile.model().is_empty() {
        catalogs.models(profile).first().map(String::as_str)
    } else {
        Some(profile.model())
    }
}

fn selection_parts(id: &str) -> (&str, Option<&str>) {
    id.split_once(':')
        .map_or((id, None), |(provider, model)| (provider, Some(model)))
}

fn resolve_model<'a>(
    profiles: &'a [Profile],
    catalogs: &'a Catalogs,
    selection: &'a str,
) -> Option<(&'a Profile, &'a str)> {
    // Existing session and default values addressed a saved profile directly.
    if let Some(profile) = profiles.iter().find(|profile| profile.id == selection) {
        return fallback_model(profile, catalogs).map(|model| (profile, model));
    }
    let (id, model) = selection_parts(selection);
    let provider = profiles.iter().find(|profile| profile.id == id)?;
    let model = model.filter(|model| {
        !model.is_empty() && model.len() <= 256 && !model.chars().any(char::is_control)
    })?;
    Some((provider, model))
}

fn choice_label((provider, model): (&Profile, &str)) -> String {
    format!("{} · {model}", provider.name)
}

fn model_id(profile: &Profile, model: &str) -> String {
    format!("{}:{model}", profile.id)
}

fn listed_models<'a>(
    profile: &'a Profile,
    catalogs: &'a Catalogs,
) -> (Option<&'a str>, &'a [String]) {
    let known = catalogs.models(profile);
    let fallback = profile.model();
    (
        Some(fallback).filter(|fallback| {
            !fallback.is_empty() && !known.iter().any(|model| model == fallback)
        }),
        known,
    )
}

pub(super) fn picker(
    ui: &mut Ui,
    id: &mut String,
    settings: &SettingsState,
    catalogs: &Catalogs,
    width: Option<f32>,
) -> bool {
    let profiles = Profile::read_all(settings);
    let default_label = default_model(settings, catalogs, &profiles).map_or_else(
        || "使用全局默认模型".into(),
        |selection| format!("默认 · {}", choice_label(selection)),
    );
    let selected = resolve_model(&profiles, catalogs, id);
    let display = if id.is_empty() {
        default_label.clone()
    } else {
        selected.map_or_else(|| "请选择模型".into(), choice_label)
    };
    let mut picked = None;
    let picker = egui::ComboBox::from_id_salt("model-profile")
        .selected_text(&display)
        .height(360.)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let picker = if let Some(width) = width {
        picker.width(width).truncate()
    } else {
        picker
    };
    picker
        .show_ui(ui, |ui| {
            if ui.selectable_label(id.is_empty(), &default_label).clicked() {
                picked = Some(String::new());
                ui.close();
            }
            for provider in &profiles {
                let (fallback, known) = listed_models(provider, catalogs);
                egui::CollapsingHeader::new(&provider.name)
                    .id_salt(&provider.id)
                    .default_open(profiles.len() == 1 || selection_parts(id).0 == provider.id)
                    .show(ui, |ui| {
                        if known.is_empty() && fallback.is_none() {
                            ui.label(if catalogs.loading(&provider.id) {
                                "正在读取模型…"
                            } else {
                                "请在大模型配置中刷新或填写备用模型"
                            });
                        }
                        for model in fallback.into_iter().chain(known.iter().map(String::as_str)) {
                            let active = selected.is_some_and(|(active, name)| {
                                active.id == provider.id && name == model
                            });
                            if ui.selectable_label(active, model).clicked() {
                                picked = Some(model_id(provider, model));
                                ui.close();
                            }
                        }
                    });
            }
        })
        .response
        .on_hover_text(display);
    if let Some(selection) = picked.filter(|selection| selection.as_str() != id.as_str()) {
        *id = selection;
        true
    } else {
        false
    }
}

impl TomatoApp {
    pub(super) fn update_model_catalogs(&mut self, ctx: &egui::Context) {
        let changed = self.model_catalogs.poll();
        if self.ssh_ai_pane.is_some()
            || self.ai_dialog.is_some()
            || (self.section == 4 && self.settings_page == super::settings::Page::Models)
        {
            self.model_catalogs
                .discover(&self.settings, self.runtime.as_ref(), ctx);
        }
        if changed
            && self.provider_dialog.is_none()
            && self.ai_sql_setup.is_some()
            && selected(&self.settings, &self.model_catalogs, "").is_some()
        {
            self.resume_ai_sql_setup();
        }
    }

    pub(super) fn model_settings_view(&mut self, ui: &mut Ui) {
        egui::Frame::NONE.inner_margin(20).show(ui, |ui| {
            let mut profiles = Profile::read_all(&self.settings);
            ui.horizontal(|ui| {
                ui.label(RichText::new("大模型配置").size(20.).strong());
                if ui
                    .add_enabled(
                        profiles.len() < Profile::LIMIT,
                        egui::Button::new("添加服务商"),
                    )
                    .clicked()
                {
                    self.provider_dialog = Some(ProviderDialog::Choose);
                }
            });
            ui.separator();

            let ssh_tabs = self.tabs.iter().filter(|tab| {
                tab.workspace_visible() && super::ssh_commands::ssh_terminal(tab).is_some()
            });
            if ssh_tabs.clone().next().is_some() {
                let mut open = None;
                ui.collapsing("打开会话 AI", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for tab in ssh_tabs {
                            if ui.button(&tab.title).clicked() {
                                open = Some(tab.id.clone());
                            }
                        }
                    });
                });
                if let Some(id) = open {
                    self.open_ssh_assistant(&id);
                    return;
                }
            }

            if profiles.is_empty() {
                ui.label("添加服务商后可选择模型");
                return;
            }
            let default = default_model(&self.settings, &self.model_catalogs, &profiles);
            match list::show(
                ui,
                &profiles,
                &self.model_catalogs,
                default,
                self.runtime.is_some(),
            ) {
                Some(list::Action::SetDefault(id)) => {
                    let mut next = self.settings.clone();
                    Profile::set_default(&mut next, id);
                    self.save_model_preferences(next);
                }
                Some(list::Action::Edit(id)) => {
                    if let Some(profile) = profiles.iter().find(|profile| profile.id == id) {
                        self.provider_dialog =
                            Some(ProviderDialog::Form(Box::new(Draft::edit(profile))));
                    }
                }
                Some(list::Action::Refresh(id)) => {
                    if let (Some(profile), Some(runtime)) = (
                        profiles.iter().find(|profile| profile.id == id),
                        &self.runtime,
                    ) {
                        self.model_catalogs.refresh(profile, runtime, ui.ctx());
                    }
                }
                Some(list::Action::Remove(id)) => {
                    profiles.retain(|profile| profile.id != id);
                    let mut next = self.settings.clone();
                    if selection_parts(Profile::default_id(&next)).0 == id {
                        Profile::set_default(&mut next, String::new());
                    }
                    match Profile::store_all(&profiles, &mut next) {
                        Ok(()) => self.save_model_preferences(next),
                        Err(error) => self.error = Some(format!("保存模型配置失败：{error}")),
                    }
                }
                None => {}
            }
        });
    }

    fn save_model_preferences(&mut self, next: SettingsState) {
        match self.preferences.save(&next) {
            Ok(()) => self.settings = next,
            Err(error) => self.error = Some(format!("保存模型配置失败：{error}")),
        }
    }

    pub(super) fn model_provider_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.provider_dialog.take() else {
            return;
        };
        let title = match &dialog {
            ProviderDialog::Choose => "选择服务商",
            ProviderDialog::Form(draft) if draft.profile.is_some() => "编辑服务商",
            ProviderDialog::Form(_) => "添加服务商",
        };
        let width = (ctx.content_rect().width() - 60.).clamp(300., 660.);
        let height = (ctx.content_rect().height() - 130.).clamp(180., 520.);
        let mut action = None;
        let response =
            crate::native_dialog::Modal::new(egui::Id::new("ai-service-provider"), title)
                .width(width + 36.)
                .show(ctx, |ui| {
                    ui.set_width(width);
                    ui.heading(title);
                    ui.separator();
                    match &mut dialog {
                        ProviderDialog::Choose => {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.y = 8.;
                                for preset in PRESETS {
                                    if ui.button(preset.name).clicked() {
                                        action = Some(ProviderAction::Choose(Some(preset)));
                                    }
                                }
                                if ui.button("自定义兼容接口").clicked() {
                                    action = Some(ProviderAction::Choose(None));
                                }
                            });
                        }
                        ProviderDialog::Form(draft) => {
                            egui::ScrollArea::vertical()
                                .max_height(height)
                                .min_scrolled_height(height)
                                .show(ui, |ui| {
                                    draft.fields(ui);
                                    ui.checkbox(
                                        &mut draft.settings.include_schema,
                                        "AI SQL 生成时发送表结构",
                                    );
                                    if let Some(error) = &draft.error {
                                        ui.colored_label(Color32::from_rgb(176, 48, 48), error);
                                    }
                                });
                        }
                    }
                    ui.add_space(8.);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("取消").clicked() {
                            action = Some(ProviderAction::Cancel);
                        }
                        if let ProviderDialog::Form(draft) = &dialog
                            && ui
                                .add_enabled(
                                    draft.can_save(),
                                    crate::theme::green_button("保存服务商"),
                                )
                                .clicked()
                        {
                            action = Some(ProviderAction::Save);
                        }
                    });
                });
        if response.cancel_requested() || matches!(action, Some(ProviderAction::Cancel)) {
            return;
        }
        match action {
            Some(ProviderAction::Choose(preset)) => {
                dialog = ProviderDialog::Form(Box::new(Draft::new(preset)));
                ctx.request_repaint();
            }
            Some(ProviderAction::Save) => {
                if let ProviderDialog::Form(draft) = &mut dialog {
                    match self.save_provider(draft) {
                        Ok(()) => {
                            if selected(&self.settings, &self.model_catalogs, "").is_some() {
                                self.resume_ai_sql_setup();
                            }
                            ctx.request_repaint();
                            return;
                        }
                        Err(error) => draft.error = Some(format!("保存服务商失败：{error}")),
                    }
                }
            }
            Some(ProviderAction::Cancel) | None => {}
        }
        self.provider_dialog = Some(dialog);
    }

    fn save_provider(&mut self, draft: &Draft) -> anyhow::Result<()> {
        let mut profiles = Profile::read_all(&self.settings);
        let mut next = self.settings.clone();
        let name = draft.name.trim().to_owned();
        if let Some(original) = &draft.profile {
            let target = profiles
                .iter_mut()
                .find(|profile| profile.id == original.id)
                .ok_or_else(|| anyhow::anyhow!("服务商已删除"))?;
            let mut edited = target.clone().with_settings(&draft.settings);
            edited.name = name;
            *target = edited;
        } else {
            anyhow::ensure!(profiles.len() < Profile::LIMIT, "服务商数量已达上限");
            let profile = Profile::new(name, &draft.settings);
            if Profile::default_id(&next).is_empty() {
                Profile::set_default(&mut next, profile.id.clone());
            }
            profiles.push(profile);
        }
        Profile::store_all(&profiles, &mut next)?;
        self.preferences.save(&next)?;
        self.settings = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{click_app, render_frame_with_events};

    fn text_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() / 2.)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing label {label}"))
    }

    #[test]
    fn built_in_presets_only_need_a_key_to_save() {
        for preset in PRESETS {
            let mut draft = Draft::new(Some(preset));
            assert_eq!(draft.name, preset.name);
            assert_eq!(draft.settings.base, preset.base);
            assert_eq!(draft.settings.model, preset.model);
            assert!(matches!(draft.initial_focus, Some(InitialFocus::Key)));
            assert!(draft.settings.key.is_empty());
            assert!(!draft.can_save());
            draft.settings.key = "fixture-key".into();
            assert!(draft.can_save());
        }
    }

    #[test]
    fn provider_modal_saves_a_key_and_model_rows_set_the_default() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let ctx = egui::Context::default();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
        let endpoint = format!("http://{}/v1", listener.local_addr()?);
        let (requests, received) = std::sync::mpsc::channel();
        let server =
            runtime.spawn(async move {
                let routes = axum::Router::new().route("/v1/models", axum::routing::get(
                move |headers: axum::http::HeaderMap| {
                    let _ = requests.send(headers[axum::http::header::AUTHORIZATION].clone());
                    async { axum::Json(serde_json::json!({
                        "data": [{"id": "deepseek-flash"}, {"id": "fixture-reasoner:latest"}]
                    })) }
                },
            ));
                axum::serve(listener, routes).await
            });
        let mut app = TomatoApp::with_repository(
            &ctx,
            runtime,
            ConnectionFileRepository::new(directory.path().join("connections.json")),
        );
        app.section = 4;
        app.settings_page = settings::Page::Models;
        let output = render_frame_with_events(&ctx, &mut app, vec![]);
        click_app(&ctx, &mut app, text_center(&output, "添加服务商"));
        let expanded = render_frame_with_events(&ctx, &mut app, vec![]);
        assert!(app.root_modal_open());
        assert!(matches!(app.provider_dialog, Some(ProviderDialog::Choose)));
        assert!(text_center(&expanded, "DeepSeek").y > text_center(&expanded, "选择服务商").y);
        click_app(&ctx, &mut app, text_center(&expanded, "DeepSeek"));
        render_frame_with_events(&ctx, &mut app, vec![]);

        let field_rect = || {
            let focused = ctx
                .memory(|memory| memory.focused())
                .expect("focused field");
            let rect = ctx
                .read_response(focused)
                .expect("field geometry")
                .interact_rect;
            assert!(rect.width() >= 600., "input width was {}", rect.width());
            assert!(rect.height() >= 38., "input height was {}", rect.height());
            rect
        };
        let key_field = field_rect();
        let key_id = ctx
            .memory(|memory| memory.focused())
            .expect("focused Key field");
        let key = format!("fixture-{}", "MaskedKey".repeat(14));
        let output =
            render_frame_with_events(&ctx, &mut app, vec![egui::Event::Paste(key.clone())]);
        assert!(app.provider_dialog.as_ref().is_some_and(
            |dialog| matches!(dialog, ProviderDialog::Form(draft) if draft.settings.key == key)
        ));
        assert!(!output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Text(text) if text.galley.job.text.contains("MaskedKey")
        )));

        let previous_field = || {
            [true, false]
                .map(|pressed| egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                })
                .to_vec()
        };
        let mut last_field = key_field;
        for _ in 0..3 {
            render_frame_with_events(&ctx, &mut app, previous_field());
            render_frame_with_events(&ctx, &mut app, vec![]);
            let field = field_rect();
            assert!(field.bottom() < last_field.top());
            last_field = field;
        }
        let key_field = ctx
            .read_response(key_id)
            .expect("Key field after focus changes")
            .interact_rect;
        click_app(
            &ctx,
            &mut app,
            egui::pos2(key_field.right() - 16., key_field.center().y),
        );
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(key_id));
        render_frame_with_events(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
        let Some(ProviderDialog::Form(draft)) = &mut app.provider_dialog else {
            panic!("provider editor");
        };
        let entered = draft.settings.key.clone();
        assert_eq!(entered.len(), key.len() + 1);
        draft.settings.base = endpoint;
        let output = render_frame_with_events(&ctx, &mut app, vec![]);
        click_app(&ctx, &mut app, text_center(&output, "保存服务商"));
        assert!(app.provider_dialog.is_none());
        assert!(!app.root_modal_open());
        let profile = Profile::read_all(&app.settings)
            .pop()
            .expect("saved profile");
        assert_eq!(profile.settings().key, entered);
        render_frame_with_events(&ctx, &mut app, vec![]);
        let timeout = std::time::Duration::from_secs(5);
        let authorization = received.recv_timeout(timeout)?;
        assert!(authorization.to_str()? == format!("Bearer {entered}"));
        let deadline = std::time::Instant::now() + timeout;
        let output = loop {
            let output = render_frame_with_events(&ctx, &mut app, vec![]);
            if app.model_catalogs.models(&profile).len() == 2 {
                break output;
            }
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "model discovery did not complete"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let reasoner = text_center(&output, "fixture-reasoner:latest");
        let set_default = text_center(&output, "设为默认");
        assert!((set_default.y - reasoner.y).abs() < 4.);
        click_app(&ctx, &mut app, set_default);
        let selected = selected(&app.settings, &app.model_catalogs, "").expect("selected default");
        assert_eq!(selected.model, "fixture-reasoner:latest");
        assert!(selected.key == entered);
        assert_eq!(Profile::read_all(&app.settings).len(), 1);
        let persisted = tomato_core::preferences::PreferencesRepository::new(
            directory.path().join("global.json"),
        )
        .load()?;
        assert_eq!(
            Profile::default_id(&persisted),
            model_id(&profile, "fixture-reasoner:latest")
        );
        server.abort();
        Ok(())
    }
}

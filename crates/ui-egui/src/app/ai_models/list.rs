use super::*;

const ROW_HEIGHT: f32 = 32.;

pub(super) enum Action {
    Refresh(String),
    Edit(String),
    Remove(String),
    SetDefault(String),
}

pub(super) fn show(
    ui: &mut Ui,
    profiles: &[Profile],
    catalogs: &Catalogs,
    default: Option<(&Profile, &str)>,
    can_refresh: bool,
) -> Option<Action> {
    let groups: Vec<_> = profiles
        .iter()
        .map(|profile| {
            let (fallback, models) = listed_models(profile, catalogs);
            (profile, fallback, models)
        })
        .collect();
    let count = groups
        .iter()
        .map(|(_, fallback, models)| 1 + usize::from(fallback.is_some()) + models.len())
        .sum();
    ui.spacing_mut().item_spacing.y = 0.;
    egui::ScrollArea::vertical()
        .id_salt("global-model-list")
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, count, |ui, rows| {
            let mut action = None;
            let mut offset = 0;
            for (profile, fallback, models) in groups {
                let end = offset + 1 + usize::from(fallback.is_some()) + models.len();
                for row in rows.start.max(offset)..rows.end.min(end) {
                    let clicked = if row == offset {
                        provider_row(ui, profile, catalogs, can_refresh)
                    } else {
                        let index = row - offset - 1;
                        let model = match fallback {
                            Some(model) if index == 0 => model,
                            Some(_) => &models[index - 1],
                            None => &models[index],
                        };
                        let is_default = default.is_some_and(|(provider, name)| {
                            provider.id == profile.id && name == model
                        });
                        model_row(ui, profile, model, is_default)
                    };
                    action = clicked.or(action);
                }
                if end >= rows.end {
                    break;
                }
                offset = end;
            }
            action
        })
        .inner
}

fn row(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    contents: impl FnOnce(&mut Ui) -> Option<Action>,
) -> Option<Action> {
    ui.push_id(id, |ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), ROW_HEIGHT),
            egui::Layout::right_to_left(egui::Align::Center),
            contents,
        )
        .inner
    })
    .inner
}

fn provider_row(
    ui: &mut Ui,
    profile: &Profile,
    catalogs: &Catalogs,
    can_refresh: bool,
) -> Option<Action> {
    row(ui, ("provider", &profile.id), |ui| {
        ui.painter()
            .rect_filled(ui.max_rect(), 0., Color32::from_gray(245));
        let remove = ui.button("删除").clicked();
        let edit = ui.button("编辑").clicked();
        let loading = catalogs.loading(&profile.id);
        let refresh = ui
            .add_enabled(can_refresh && !loading, egui::Button::new("刷新模型"))
            .clicked();
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(8.);
            ui.add(egui::Label::new(RichText::new(&profile.name).strong()).truncate());
            if loading {
                ui.spinner();
            } else if let Some(error) = catalogs.error(&profile.id) {
                ui.add(egui::Label::new(error).truncate())
                    .on_hover_text(error);
            }
        });
        if remove {
            Some(Action::Remove(profile.id.clone()))
        } else if edit {
            Some(Action::Edit(profile.id.clone()))
        } else {
            refresh.then(|| Action::Refresh(profile.id.clone()))
        }
    })
}

fn model_row(ui: &mut Ui, profile: &Profile, model: &str, is_default: bool) -> Option<Action> {
    row(ui, ("model", &profile.id, model), |ui| {
        let clicked = if is_default {
            ui.label("默认");
            false
        } else {
            ui.button("设为默认").clicked()
        };
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(22.);
            ui.add(egui::Label::new(model).truncate())
                .on_hover_text(model);
        });
        clicked.then(|| Action::SetDefault(model_id(profile, model)))
    })
}

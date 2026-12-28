//! Owns modal drafts and asynchronous generation, independently of database execution.
use super::*;
use tomato_core::ai_sql::editor::{self, Insertion};
pub(super) struct Dialog {
    tab: String,
    text: String,
    model_id: String,
    plan: Box<Plan>,
    editor: tabs::text_state::Editor,
    focus: bool,
}
pub(super) struct Plan {
    insertion: Insertion,
    selected: String,
}
impl TomatoApp {
    pub(super) fn open_ai_settings(&mut self, resume: Option<(String, bool)>) {
        if let Some(dialog) = self.ai_dialog.take() {
            dialog.editor.release(&self.context);
        }
        self.switch_module(4);
        self.settings_page = settings::Page::Models;
        self.ai_sql_setup = resume;
    }

    pub(super) fn resume_ai_sql_setup(&mut self) {
        if let Some((tab, selected)) = self.ai_sql_setup.take()
            && self.tabs.iter().any(|item| item.id == tab)
        {
            self.switch_module(0);
            self.active = Some(tab.clone());
            self.request_ai_sql(&tab, selected);
        }
    }
    pub(super) fn request_ai_sql(&mut self, id: &str, selected_prompt: bool) {
        let Some(Panel::Sql { workbench, sql, .. }) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| &tab.panel)
        else {
            return;
        };
        if workbench.ai.pending() {
            return;
        }
        if workbench.schema.trim().is_empty() {
            self.error = Some("请先选择连接和数据库".into());
            return;
        }
        if super::ai_models::selected(&self.settings, &self.model_catalogs, "").is_none() {
            self.open_ai_settings(Some((id.into(), selected_prompt)));
            return;
        }
        if sql.len() > tomato_core::ai_sql::MAX_TEXT {
            self.error = Some("SQL 文档超过 8 MiB".into());
            return;
        }
        let range = workbench.completion.selection.as_sorted_char_range();
        let offset = |value| {
            sql.char_indices()
                .nth(value)
                .map_or(sql.len(), |(index, _)| index)
        };
        let selected = &sql[offset(range.start.into())..offset(range.end.into())];
        let caret = workbench.completion.selection.primary.index.into();
        let directive = editor::directive(sql, caret);
        if selected_prompt && !tomato_core::ai_sql::is_blank(selected) {
            let prompt = selected.trim_matches(|ch: char| ch <= ' ').into();
            let plan = Plan {
                insertion: Insertion::after(sql, range.end.into()),
                selected: String::new(),
            };
            self.start_ai_sql(id, prompt, plan, "");
        } else if let Some(directive) = directive {
            let prompt = directive.prompt.into();
            let plan = Plan {
                insertion: Insertion::directive(sql, &directive),
                selected: String::new(),
            };
            self.start_ai_sql(id, prompt, plan, "");
        } else {
            self.ai_dialog = Some(Dialog {
                tab: id.into(),
                text: String::new(),
                model_id: String::new(),
                plan: Box::new(Plan {
                    insertion: Insertion::after(sql, range.end.into()),
                    selected: selected.into(),
                }),
                editor: Default::default(),
                focus: true,
            });
        }
    }
    fn start_ai_sql(&mut self, id: &str, prompt: String, plan: Plan, model_id: &str) {
        let Some(settings) =
            super::ai_models::selected(&self.settings, &self.model_catalogs, model_id)
        else {
            self.error = Some("请选择已配置的模型".into());
            return;
        };
        let held = self
            .tabs
            .iter()
            .filter_map(|tab| {
                if let Panel::Sql { workbench, .. } = &tab.panel {
                    workbench.ai.insertion.as_ref()
                } else {
                    None
                }
            })
            .fold(0usize, |sum, insertion| {
                sum.saturating_add(insertion.snapshot.capacity())
            });
        if held.saturating_add(plan.insertion.snapshot.capacity()) > 32 * 1024 * 1024 {
            self.error = Some("AI SQL 编辑快照已达 32 MiB，请等待生成完成后重试".into());
            return;
        }
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        let Panel::Sql {
            connection,
            workbench,
            ..
        } = &mut tab.panel
        else {
            return;
        };
        if workbench.ai.pending() {
            return;
        }
        let request = tomato_services::ai_sql::Request {
            structure: if settings.include_schema {
                editor::schema_context(&workbench.completion.catalog().ai_tables, &prompt)
            } else {
                String::new()
            },
            settings,
            dialect: tomato_core::catalog::DATABASE_PROFILES
                .iter()
                .find(|profile| profile.id == connection.kind().to_ascii_lowercase())
                .map_or(connection.kind(), |profile| profile.label)
                .into(),
            database: tabs::workbench::query_database(connection, &workbench.schema).into(),
            schema: if connection.kind() == "POSTGRESQL" {
                workbench.schema.clone()
            } else {
                String::new()
            },
            prompt,
            selected: plan.selected,
        };
        match self.queue.submit(Command::AiSql {
            request: Box::new(request),
        }) {
            Ok(task) => {
                workbench.ai.generation = workbench.ai.generation.wrapping_add(1);
                workbench.ai.insertion = Some(plan.insertion);
                tab.error = None;
                self.pending.insert(
                    task,
                    Pending {
                        tab_id: id.into(),
                        purpose: Purpose::AiSql(workbench.ai.generation),
                    },
                );
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }
    pub(super) fn ai_sql_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.ai_dialog.take() else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        let viewport = egui::ViewportId::from_hash_of("ai-sql-dialog");
        let capture = ctx
            .data(|data| data.get_temp::<bool>(egui::Id::new("tomato-ai-dialog-fixture")))
            .unwrap_or(false);
        if capture {
            ctx.data_mut(|data| {
                data.insert_temp(
                    egui::Id::new("tomato-capture-viewport"),
                    egui::ViewportId::ROOT,
                );
            });
        }
        let (_, closed) = crate::native_dialog::fixed_modal(
            ctx,
            viewport.0,
            "AI 生成 SQL",
            egui::vec2(560., 246.),
            |ui| {
                let origin = ui.max_rect().min;
                let at = |x, y, w, h| {
                    egui::Rect::from_min_size(origin + egui::vec2(x, y), egui::vec2(w, h))
                };
                ui.painter()
                    .rect_filled(ui.max_rect(), 0., Color32::from_gray(244));
                crate::native_dialog::gradient(
                    ui,
                    at(0., 0., 560., 39.),
                    Color32::from_gray(244),
                    Color32::from_gray(249),
                );
                ui.painter().line_segment(
                    [
                        origin + egui::vec2(0., 38.5),
                        origin + egui::vec2(560., 38.5),
                    ],
                    egui::Stroke::new(1., Color32::from_gray(200)),
                );
                ui.painter().text(
                    origin + egui::vec2(10., 19.5),
                    egui::Align2::LEFT_CENTER,
                    "描述你想查询或修改的数据",
                    egui::FontId::proportional(14.),
                    Color32::BLACK,
                );
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(12.));
                ui.visuals_mut().selection.bg_fill = Color32::from_rgb(0, 150, 201);
                ui.visuals_mut().selection.stroke = egui::Stroke::new(1., Color32::WHITE);
                let id = dialog
                    .editor
                    .prepare_id(ctx, egui::Id::new("ai-sql-prompt"));
                let output = ui
                    .scope_builder(
                        egui::UiBuilder::new().max_rect(at(4., 43., 552., 82.)),
                        |ui| {
                            TextEdit::multiline(&mut dialog.text)
                                .id(id)
                                .desired_width(552.)
                                .min_size(egui::vec2(552., 82.))
                                .desired_rows(4)
                                .char_limit(65536)
                                .hint_text("例如：查询学校标识为 10 的学生信息，按创建时间倒序")
                                .show(ui)
                        },
                    )
                    .inner;
                if std::mem::take(&mut dialog.focus) {
                    output.response.request_focus();
                }
                if ctx.memory(|memory| memory.focused()) == Some(id) {
                    ui.painter().rect_stroke(
                        output.response.rect.expand(0.5),
                        2.,
                        egui::Stroke::new(1., Color32::from_rgb(3, 158, 211)),
                        egui::StrokeKind::Inside,
                    );
                }
                ui.scope_builder(
                egui::UiBuilder::new().max_rect(at(4., 135., 552., 30.))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    ui.add(egui::Label::new(
                        RichText::new("也可以在编辑器中输入“-- ai: 需求”，将光标放在该行后按 Ctrl+I。\n生成结果只写入编辑器，不会自动执行。")
                            .size(11.).line_height(Some(15.)).color(Color32::from_gray(119)),
                    ).halign(egui::Align::Min).wrap());
                },
            );
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(at(4., 170., 552., 28.)),
                    |ui| {
                        super::ai_models::picker(
                            ui,
                            &mut dialog.model_id,
                            &self.settings,
                            &self.model_catalogs,
                            None,
                        );
                    },
                );
                dialog.editor.trim(ctx);
                let valid = !tomato_core::ai_sql::is_blank(&dialog.text);
                let ok = ui
                    .add_enabled_ui(valid, |ui| {
                        crate::native_dialog::button(ui, at(390., 213., 75., 24.), "生成", true)
                    })
                    .inner;
                accept = ok.clicked();
                let cancel_button =
                    crate::native_dialog::button(ui, at(475., 213., 75., 24.), "取消", false);
                cancel = cancel_button.clicked();
                if capture {
                    if let Some(image) = ui.input(|input| {
                        input.events.iter().find_map(|event| {
                            if let egui::Event::Screenshot {
                                viewport_id, image, ..
                            } = event
                                && *viewport_id == ctx.viewport_id()
                            {
                                Some(image.clone())
                            } else {
                                None
                            }
                        })
                    }) {
                        ctx.data_mut(|data| {
                            data.insert_temp(egui::Id::new("tomato-capture-image"), image);
                        });
                    }
                    if let Some(path) = std::env::var_os("TOMATO_UI_CAPTURE").map(PathBuf::from) {
                        let field = output.response.rect;
                        let _ = std::fs::write(path.with_extension("dialog.json"), serde_json::json!({
                        "ready": true, "clientWidth": ui.max_rect().width(), "clientHeight": ui.max_rect().height(),
                        "okX": ok.rect.left() - origin.x, "okY": ok.rect.top() - origin.y,
                        "okWidth": ok.rect.width(), "okHeight": ok.rect.height(),
                        "fields": [[field.left() - origin.x, field.top() - origin.y, field.width(), field.height()]],
                        "httpRequested": false, "settingsSaved": false
                    }).to_string());
                    }
                }
            },
        );
        if cancel || closed {
            dialog.editor.release(ctx);
        } else if accept {
            dialog.editor.release(ctx);
            self.start_ai_sql(
                &dialog.tab,
                dialog.text.trim_matches(|ch: char| ch <= ' ').into(),
                *dialog.plan,
                &dialog.model_id,
            );
        } else {
            self.ai_dialog = Some(dialog);
        }
    }
}

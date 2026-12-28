//! Modal dialogs live in their current viewport. Modeless dialogs use desktop windows.
use super::placement;
use egui::{
    Align2, Color32, Context, Frame, Id, InnerResponse, Key, LayerId, Modifiers, Order, Pos2, Rect,
    Stroke, Ui, Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId, vec2,
};

#[cfg(all(test, windows))]
mod tests;

pub(crate) struct Window<'a> {
    embedded: egui::Window<'a>,
    title: String,
    id: Id,
    open: Option<&'a mut bool>,
    size: Vec2,
    min_size: Option<Vec2>,
    position: Option<Pos2>,
    resizable: bool,
    fit_height: bool,
    scroll: bool,
    modal: bool,
    anchored: bool,
}

impl<'a> Window<'a> {
    pub(crate) fn new(title: impl Into<String>) -> Self {
        let title = title.into();
        Self {
            embedded: egui::Window::new(title.clone()).order(Order::Foreground),
            id: Id::new(&title),
            title,
            open: None,
            size: vec2(340., 420.),
            min_size: None,
            position: None,
            resizable: true,
            fit_height: true,
            scroll: false,
            modal: true,
            anchored: false,
        }
    }

    pub(crate) fn non_modal(title: impl Into<String>) -> Self {
        let mut window = Self::new(title);
        window.modal = false;
        window.embedded = window.embedded.order(Order::Middle);
        window
    }

    pub(crate) fn id(mut self, id: Id) -> Self {
        self.id = id;
        self.embedded = self.embedded.id(id);
        self
    }

    pub(crate) fn open(mut self, open: &'a mut bool) -> Self {
        self.open = Some(open);
        self
    }

    pub(crate) fn default_size(mut self, size: impl Into<Vec2>) -> Self {
        self.size = size.into();
        self.fit_height = false;
        self.embedded = self.embedded.default_size(self.size);
        self
    }

    pub(crate) fn default_width(mut self, width: f32) -> Self {
        self.size.x = width;
        self.embedded = self.embedded.default_width(width);
        self
    }

    pub(crate) fn min_size(mut self, size: impl Into<Vec2>) -> Self {
        let size = size.into();
        self.min_size = Some(size);
        self.embedded = self.embedded.min_size(size);
        self
    }

    pub(crate) fn default_pos(mut self, position: Pos2) -> Self {
        self.position = Some(position);
        self.embedded = self.embedded.default_pos(position);
        self
    }

    pub(crate) fn anchor(mut self, align: Align2, offset: Vec2) -> Self {
        self.embedded = self.embedded.anchor(align, offset);
        self.anchored = true;
        self
    }

    pub(crate) fn constrain_to(mut self, bounds: Rect) -> Self {
        self.embedded = self.embedded.constrain_to(bounds);
        self
    }

    pub(crate) fn collapsible(mut self, collapsible: bool) -> Self {
        self.embedded = self.embedded.collapsible(collapsible);
        self
    }

    pub(crate) fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self.embedded = self.embedded.resizable(resizable);
        self
    }

    pub(crate) fn vscroll(mut self, scroll: bool) -> Self {
        self.scroll = scroll;
        self.embedded = self.embedded.vscroll(scroll);
        self
    }

    pub(crate) fn show<R>(
        mut self,
        ctx: &Context,
        mut content: impl FnMut(&mut Ui) -> R,
    ) -> Option<InnerResponse<Option<R>>> {
        if self.open.as_deref() == Some(&false) {
            return None;
        }
        if self.modal || ctx.embed_viewports() {
            let mut window = self.embedded;
            if self.modal {
                let layer = LayerId::new(Order::Foreground, self.id);
                ctx.memory_mut(|memory| memory.set_modal_layer(layer));
                ctx.layer_painter(layer).rect_filled(
                    ctx.content_rect(),
                    0,
                    Color32::from_black_alpha(100),
                );
                if self.position.is_none() && !self.anchored {
                    let size = if self.fit_height {
                        vec2(self.size.x, 200.)
                    } else {
                        self.size.min(ctx.content_rect().size())
                    };
                    window = window.default_pos(ctx.content_rect().center() - size / 2.);
                }
                if let Some(open) = self.open.as_deref_mut()
                    && ctx.memory(|memory| memory.top_modal_layer() == Some(layer))
                    && !egui::Popup::is_any_open(ctx)
                    && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
                {
                    *open = false;
                    return None;
                }
            }
            let content = |ui: &mut Ui| {
                finish_layout(ui);
                content(ui)
            };
            return match self.open {
                Some(open) => window.open(open).show(ctx, content),
                None => window.show(ctx, content),
            };
        }
        let fit_height = self.fit_height && !self.resizable;
        let size = if fit_height {
            vec2(self.size.x, 200.)
        } else {
            self.size
        };
        let mut builder = builder(self.title, size, self.resizable, self.open.is_some());
        if let Some(min_size) = self.min_size {
            builder = builder.with_min_inner_size(min_size);
        }
        let (rendered, input) = show_viewport(
            ctx,
            self.id,
            builder,
            size,
            self.position,
            |ui| {
                if self.scroll {
                    frame(ui).show(ui, |ui| {
                        egui::ScrollArea::vertical().show(ui, &mut content).inner
                    })
                } else {
                    frame(ui).show(ui, &mut content)
                }
            },
            fit_height,
        );
        if input.close_requested
            && let Some(open) = self.open
        {
            *open = false;
        }
        Some(InnerResponse::new(Some(rendered.inner), rendered.response))
    }
}

pub(crate) struct Modal {
    title: String,
    embedded: egui::Modal,
    width: f32,
    decorations: bool,
}

impl Modal {
    pub(crate) fn new(id: Id, title: impl Into<String>) -> Self {
        Self::with_embedded(title, egui::Modal::new(id))
    }

    pub(crate) fn with_embedded(title: impl Into<String>, embedded: egui::Modal) -> Self {
        Self {
            title: title.into(),
            embedded,
            width: 360.,
            decorations: true,
        }
    }

    pub(crate) fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub(crate) fn decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }

    pub(crate) fn frame(mut self, frame: Frame) -> Self {
        self.embedded = self.embedded.frame(frame);
        self
    }

    pub(crate) fn backdrop_color(mut self, color: Color32) -> Self {
        self.embedded = self.embedded.backdrop_color(color);
        self
    }

    pub(crate) fn show(self, ctx: &Context, mut content: impl FnMut(&mut Ui)) -> ModalResponse {
        let mut close = false;
        let response = self.embedded.show(ctx, |ui| {
            finish_layout(ui);
            ui.set_width(self.width.min((ctx.content_rect().width() - 24.).max(1.)));
            if self.decorations {
                ui.horizontal(|ui| {
                    ui.strong(self.title);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.small_button("×").on_hover_text("关闭").clicked();
                    });
                });
                ui.separator();
            }
            content(ui);
        });
        ModalResponse {
            embedded: response,
            close,
        }
    }
}

pub(crate) struct ModalResponse {
    embedded: egui::ModalResponse<()>,
    close: bool,
}

impl ModalResponse {
    #[cfg(test)]
    pub(super) fn rect(&self) -> Rect {
        self.embedded.response.rect
    }

    pub(crate) fn should_close(&self) -> bool {
        self.close || self.embedded.should_close()
    }

    pub(crate) fn cancel_requested(&self) -> bool {
        self.close
            || (self.embedded.is_top_modal
                && !self.embedded.any_popup_open
                && self
                    .embedded
                    .response
                    .ctx
                    .input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
    }

    pub(crate) fn enter_pressed(&self) -> bool {
        self.embedded.is_top_modal && enter_pressed(&self.embedded.response.ctx)
    }
}

pub(crate) fn fixed_modal<T>(
    ctx: &Context,
    id: Id,
    title: &str,
    size: Vec2,
    content: impl FnOnce(&mut Ui) -> T,
) -> (T, bool) {
    let response = egui::Modal::new(id)
        .area(egui::Modal::default_area(id).constrain_to(placement::visible_window_area(ctx)))
        .frame(Frame::NONE.fill(ctx.global_style().visuals.window_fill()))
        .show(ctx, |ui| {
            finish_layout(ui);
            ui.set_width(size.x);
            let close = ui
                .horizontal(|ui| {
                    ui.add_space(8.);
                    ui.strong(title);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.small_button("×").on_hover_text("关闭").clicked()
                    })
                    .inner
                })
                .inner;
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let inner = ui
                .scope_builder(egui::UiBuilder::new().max_rect(rect), content)
                .inner;
            (inner, close)
        });
    let cancelled = response.inner.1
        || (response.is_top_modal
            && !response.any_popup_open
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)));
    (response.inner.0, cancelled)
}

fn finish_layout(ui: &Ui) {
    if ui.is_sizing_pass() {
        ui.request_discard("measure modal dialog");
    }
}

fn frame(ui: &Ui) -> Frame {
    Frame::window(ui.style())
        .corner_radius(0)
        .stroke(Stroke::NONE)
        .outer_margin(0)
}

fn builder(title: String, size: Vec2, resizable: bool, close: bool) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(size)
        .with_taskbar(true)
        .with_clamp_size_to_monitor_size(true)
        .with_resizable(resizable)
        .with_minimize_button(true)
        .with_maximize_button(resizable)
        .with_close_button(close)
}

#[derive(Default)]
struct NativeInput {
    close_requested: bool,
}

fn enter_pressed(ctx: &Context) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: Key::Enter,
                    pressed: true,
                    repeat: false,
                    ..
                }
            )
        })
    })
}

fn show_viewport<T>(
    ctx: &Context,
    id: Id,
    mut builder: ViewportBuilder,
    size: Vec2,
    position: Option<Pos2>,
    mut content: impl FnMut(&mut Ui) -> InnerResponse<T>,
    fit_height: bool,
) -> (InnerResponse<T>, NativeInput) {
    let parent = ctx.viewport_id();
    let viewport = ViewportId::from_hash_of(("tomato-dialog", parent, id));
    let first = !ctx.input(|input| input.raw.viewports.contains_key(&viewport));
    if let Some(point) = position {
        if first && let Some(origin) = ctx.input(|input| input.viewport().inner_rect.map(|r| r.min))
        {
            builder = builder.with_position(origin + point.to_vec2());
        }
    } else {
        builder = placement::prepare(
            ctx,
            viewport,
            builder,
            first,
            placement::owner_rect(ctx, parent),
            size,
        );
    }
    let mut input = NativeInput::default();
    let rendered = ctx.show_viewport_immediate(viewport, builder, |ui, class| {
        if position.is_none() {
            placement::correct(ui, viewport);
        }
        let native = class == ViewportClass::Immediate;
        let area = ui.max_rect();
        ui.painter()
            .rect_filled(area, 0, ui.visuals().window_fill());
        let rendered = ui.push_id(viewport, &mut content).inner;
        if native && fit_height {
            let needed = vec2(
                area.width().max(rendered.response.rect.width().ceil()),
                rendered.response.rect.height().ceil().max(48.),
            );
            if (area.size() - needed).abs().max_elem() > 1. {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::InnerSize(needed));
            }
        }
        input.close_requested |= native && ui.input(|input| input.viewport().close_requested());
        rendered
    });
    (rendered, input)
}

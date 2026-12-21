//! Application dialogs use separate desktop windows, with embedded rendering for headless hosts.
use super::placement;
use egui::{
    Align2, Color32, Context, Frame, Id, InnerResponse, Key, Modifiers, Pos2, Rect, Stroke, Ui,
    Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId, vec2,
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
}

impl<'a> Window<'a> {
    pub(crate) fn new(title: impl Into<String>) -> Self {
        let title = title.into();
        Self {
            embedded: egui::Window::new(title.clone()),
            id: Id::new(&title),
            title,
            open: None,
            size: vec2(340., 420.),
            min_size: None,
            position: None,
            resizable: true,
            fit_height: true,
            scroll: false,
        }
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
        self,
        ctx: &Context,
        mut content: impl FnMut(&mut Ui) -> R,
    ) -> Option<InnerResponse<Option<R>>> {
        if !detached(ctx) {
            return match self.open {
                Some(open) => self.embedded.open(open).show(ctx, content),
                None => self.embedded.show(ctx, content),
            };
        }
        if self.open.as_deref() == Some(&false) {
            return None;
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
    id: Id,
    title: String,
    embedded: egui::Modal,
    width: f32,
    decorations: bool,
    backdrop: Color32,
    frame: Option<Frame>,
}

impl Modal {
    pub(crate) fn new(id: Id, title: impl Into<String>) -> Self {
        Self::with_embedded(id, title, egui::Modal::new(id))
    }

    pub(crate) fn with_embedded(id: Id, title: impl Into<String>, embedded: egui::Modal) -> Self {
        Self {
            id,
            title: title.into(),
            embedded,
            width: 360.,
            decorations: true,
            backdrop: Color32::from_black_alpha(100),
            frame: None,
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
        self.frame = Some(frame);
        self.embedded = self.embedded.frame(frame);
        self
    }

    pub(crate) fn backdrop_color(mut self, color: Color32) -> Self {
        self.backdrop = color;
        self.embedded = self.embedded.backdrop_color(color);
        self
    }

    pub(crate) fn show(self, ctx: &Context, mut content: impl FnMut(&mut Ui)) -> ModalResponse {
        if !detached(ctx) {
            return ModalResponse {
                embedded: Some(self.embedded.show(ctx, content)),
                native: NativeInput::default(),
                backdrop_clicked: false,
            };
        }
        let backdrop = egui::Modal::new(self.id)
            .backdrop_color(self.backdrop)
            .frame(Frame::NONE)
            .show(ctx, |_| ());
        let size = vec2(self.width, 200.);
        let (_, input) = show_viewport(
            ctx,
            self.id,
            builder(self.title, size, false, true).with_decorations(self.decorations),
            size,
            None,
            |ui| {
                self.frame
                    .unwrap_or_else(|| frame(ui))
                    .show(ui, &mut content)
            },
            true,
        );
        ModalResponse {
            embedded: None,
            native: input,
            backdrop_clicked: backdrop.backdrop_response.clicked(),
        }
    }
}

pub(crate) struct ModalResponse {
    embedded: Option<egui::ModalResponse<()>>,
    native: NativeInput,
    backdrop_clicked: bool,
}

impl ModalResponse {
    pub(crate) fn should_close(&self) -> bool {
        self.embedded
            .as_ref()
            .is_some_and(egui::ModalResponse::should_close)
            || self.native.close_requested
            || self.native.escape
            || self.backdrop_clicked
    }

    pub(crate) fn cancel_requested(&self) -> bool {
        self.native.close_requested
            || self.native.escape
            || self.embedded.as_ref().is_some_and(|r| {
                r.is_top_modal
                    && r.response
                        .ctx
                        .input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            })
    }

    pub(crate) fn enter_pressed(&self) -> bool {
        self.native.enter
            || self
                .embedded
                .as_ref()
                .is_some_and(|r| r.is_top_modal && enter_pressed(&r.response.ctx))
    }
}

fn detached(ctx: &Context) -> bool {
    cfg!(windows) && !ctx.embed_viewports()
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
        .with_taskbar(false)
        .with_clamp_size_to_monitor_size(true)
        .with_resizable(resizable)
        .with_minimize_button(false)
        .with_maximize_button(resizable)
        .with_close_button(close)
}

#[derive(Default)]
struct NativeInput {
    close_requested: bool,
    escape: bool,
    enter: bool,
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
        let popup_open = egui::Popup::is_any_open(ui.ctx());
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
        input.escape |= !popup_open && ui.input(|i| i.key_pressed(Key::Escape));
        input.enter |= enter_pressed(ui.ctx());
        rendered
    });
    (rendered, input)
}

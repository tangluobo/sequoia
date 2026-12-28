//! Own egui viewports only. No operating-system input, windows or clipboard writes.
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
struct State {
    time: f64,
    events: Vec<egui::Event>,
    close: Option<egui::ViewportId>,
    text: Vec<(String, egui::Pos2)>,
    target: Option<egui::ViewportId>,
    last: Option<egui::ViewportId>,
    last_is_popup: bool,
    copied_text: Option<String>,
}
pub(crate) struct Bridge(Rc<RefCell<State>>);
impl Bridge {
    pub fn root_frame(
        &self,
        ctx: &egui::Context,
        mut root: Vec<egui::Event>,
        child: Vec<egui::Event>,
        mut draw: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let time = {
            let mut state = self.0.borrow_mut();
            state.time = state.time.max(ctx.input(|input| input.time)) + 0.1;
            if state.target.is_some() {
                state.events = child;
            } else {
                root.extend(child);
            }
            state.time
        };
        let mut modal_text = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 900.),
                )),
                time: Some(time),
                events: root,
                ..Default::default()
            },
            |ui| {
                draw(ui);
                modal_text = ui
                    .ctx()
                    .memory(|memory| memory.top_modal_layer())
                    .and_then(|layer| {
                        ui.ctx().graphics(|graphics| {
                            graphics
                                .get(layer)
                                .map(|list| State::texts(list.all_entries()))
                        })
                    });
            },
        );
        output.textures_delta.clear();
        self.finish_root(&output, modal_text);
        output
    }
    pub fn new(ctx: &egui::Context) -> Self {
        let state = Rc::new(RefCell::new(State::default()));
        let native = state.clone();
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let (time, events, close) = {
                let mut state = native.borrow_mut();
                let targeted = state
                    .target
                    .is_none_or(|target| target == viewport.ids.this);
                let events = if targeted {
                    std::mem::take(&mut state.events)
                } else {
                    Vec::new()
                };
                state.last = Some(viewport.ids.this);
                state.last_is_popup = viewport.builder.taskbar == Some(false);
                let close = (state.close == Some(viewport.ids.this))
                    .then(|| state.close.take())
                    .is_some();
                (state.time, events, close)
            };
            let rect =
                egui::Rect::from_min_size(egui::Pos2::ZERO, viewport.builder.inner_size.unwrap());
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                screen_rect: Some(rect),
                time: Some(time),
                events,
                ..Default::default()
            };
            input.viewports.insert(
                viewport.ids.this,
                egui::ViewportInfo {
                    events: if close {
                        vec![egui::ViewportEvent::Close]
                    } else {
                        Vec::new()
                    },
                    parent: Some(viewport.ids.parent),
                    inner_rect: Some(rect),
                    focused: Some(true),
                    ..Default::default()
                },
            );
            let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            // Nested native popups own the final input target and its labels.
            let mut state = native.borrow_mut();
            if state.last == Some(viewport.ids.this) {
                state.text = State::texts(output.shapes.iter());
            }
            state.capture_clipboard(&output);
            output.textures_delta.clear();
        });
        Self(state)
    }
    pub fn frame(
        &self,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        mut draw: impl FnMut(&egui::Context),
    ) {
        self.root_frame(ctx, Vec::new(), events, |_| draw(ctx));
    }

    fn finish_root(
        &self,
        output: &egui::FullOutput,
        modal_text: Option<Vec<(String, egui::Pos2)>>,
    ) {
        let mut state = self.0.borrow_mut();
        state.target = state.last.take();
        let popup = std::mem::take(&mut state.last_is_popup);
        if let Some(mut text) = modal_text.filter(|text| !popup && !text.is_empty()) {
            text.extend(State::texts(output.shapes.iter()));
            state.text = text;
            state.target = None;
        } else if state.target.is_none() {
            state.text = State::texts(output.shapes.iter());
        }
        state.capture_clipboard(output);
    }
    pub fn click(
        &self,
        ctx: &egui::Context,
        point: egui::Pos2,
        mut draw: impl FnMut(&egui::Context),
    ) {
        for pressed in [true, false] {
            self.frame(
                ctx,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                &mut draw,
            );
        }
        self.frame(ctx, Vec::new(), draw);
    }
    pub fn close_viewport(
        &self,
        ctx: &egui::Context,
        viewport: egui::ViewportId,
        draw: impl FnMut(&egui::Context),
    ) {
        self.0.borrow_mut().close = Some(viewport);
        self.frame(ctx, Vec::new(), draw);
    }
    /// The test renderer records output instead of writing the operating-system clipboard.
    pub fn take_copied_text(&self) -> Option<String> {
        self.0.borrow_mut().copied_text.take()
    }
    pub fn text(&self, text: &str) -> anyhow::Result<egui::Pos2> {
        self.0
            .borrow()
            .text
            .iter()
            .find(|(value, _)| value == text)
            .map(|(_, point)| *point)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "native control text missing: {text}; captured {:?}",
                    self.0
                        .borrow()
                        .text
                        .iter()
                        .map(|(text, _)| text)
                        .collect::<Vec<_>>()
                )
            })
    }

    pub fn last_text(&self, text: &str) -> anyhow::Result<egui::Pos2> {
        self.0
            .borrow()
            .text
            .iter()
            .rev()
            .find(|(value, _)| value == text)
            .map(|(_, point)| *point)
            .ok_or_else(|| anyhow::anyhow!("native control text missing: {text}"))
    }
}

impl State {
    fn texts<'a>(
        shapes: impl Iterator<Item = &'a egui::epaint::ClippedShape>,
    ) -> Vec<(String, egui::Pos2)> {
        shapes
            .filter_map(|shape| {
                let egui::Shape::Text(text) = &shape.shape else {
                    return None;
                };
                Some((
                    text.galley.job.text.clone(),
                    text.pos + text.galley.size() / 2.,
                ))
            })
            .collect()
    }

    fn capture_clipboard(&mut self, output: &egui::FullOutput) {
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied_text = Some(text.clone());
            }
        }
    }
}

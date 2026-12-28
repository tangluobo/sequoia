use egui::{Pos2, Response, Ui};

pub(crate) enum ItemHover {
    Pointer(Option<Pos2>),
    Widget,
}

impl ItemHover {
    pub(crate) fn new(ui: &Ui, editing: bool) -> Self {
        let (point, pressed) =
            ui.input(|input| (input.pointer.hover_pos(), input.pointer.any_down()));
        if pressed || editing {
            // Keep gesture capture and the editor's widget priority.
            return Self::Widget;
        }
        let layer = ui.layer_id();
        let point = point
            .filter(|&point| ui.ctx().layer_id_at(point) == Some(layer))
            .map(|point| {
                ui.ctx()
                    .layer_transform_from_global(layer)
                    .map_or(point, |transform| transform * point)
            });
        Self::Pointer(point)
    }

    pub(crate) fn is_over(&self, response: &Response) -> bool {
        match *self {
            // Paint against the current, clipped layout. Widget hover is based
            // on the layout registered before this frame's scroll or filter.
            Self::Pointer(Some(point)) => {
                let rect = response.interact_rect;
                response.enabled()
                    && rect.left() <= point.x
                    && point.x < rect.right()
                    && rect.top() <= point.y
                    && point.y < rect.bottom()
            }
            Self::Pointer(None) => false,
            Self::Widget => response.hovered(),
        }
    }
}

use super::*;
use egui::{RawInput, ViewportEvent, ViewportInfo, pos2};
use std::{cell::RefCell, rc::Rc};

struct Desktop {
    id: Option<ViewportId>,
    bounds: Rect,
    initial_position: Option<Pos2>,
    close: bool,
    commands: Vec<ViewportCommand>,
}

#[test]
fn dialogs_use_a_separate_viewport_and_keep_the_position_after_crossing_monitors() {
    let ctx = Context::default();
    ctx.set_embed_viewports(false);
    let root = ViewportInfo {
        inner_rect: Some(Rect::from_min_size(pos2(120., 90.), vec2(800., 600.))),
        monitor_work_area_px: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 760.))),
        native_pixels_per_point: Some(1.),
        ..Default::default()
    };
    let centered = Rect::from_min_size(pos2(440., 280.), vec2(400., 200.));
    let second_monitor = Rect::from_min_size(pos2(1280., 0.), vec2(1600., 890.));
    let moved = centered.translate(vec2(1000., 70.));
    let desktop = Rc::new(RefCell::new(Desktop {
        id: None,
        bounds: centered,
        initial_position: None,
        close: false,
        commands: Vec::new(),
    }));
    let renderer = desktop.clone();
    let root_viewport = root.clone();
    Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        assert_ne!(viewport.ids.this, ViewportId::ROOT);
        assert_eq!(viewport.ids.parent, ViewportId::ROOT);
        assert_eq!(viewport.builder.close_button, Some(true));
        assert_eq!(viewport.builder.taskbar, Some(true));
        let (bounds, close) = {
            let mut renderer = renderer.borrow_mut();
            renderer.id = Some(viewport.ids.this);
            renderer.initial_position = viewport.builder.position;
            (renderer.bounds, renderer.close)
        };
        let mut input = RawInput {
            viewport_id: viewport.ids.this,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, bounds.size())),
            ..Default::default()
        };
        input
            .viewports
            .insert(ViewportId::ROOT, root_viewport.clone());
        input.viewports.insert(
            viewport.ids.this,
            ViewportInfo {
                parent: Some(ViewportId::ROOT),
                native_pixels_per_point: Some(1.),
                outer_rect: Some(bounds),
                inner_rect: Some(bounds),
                monitor_work_area_px: Some(if second_monitor.contains(bounds.center()) {
                    second_monitor
                } else {
                    root_viewport.monitor_work_area_px.unwrap()
                }),
                events: close.then_some(ViewportEvent::Close).into_iter().collect(),
                ..Default::default()
            },
        );
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        output.textures_delta.clear();
        renderer.borrow_mut().commands = output
            .viewport_output
            .remove(&viewport.ids.this)
            .unwrap()
            .commands;
    });
    let mut open = true;
    let mut frame = || {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                root.inner_rect.unwrap().size(),
            )),
            ..Default::default()
        };
        input.viewports.insert(ViewportId::ROOT, root.clone());
        {
            let desktop = desktop.borrow();
            if let Some(id) = desktop.id {
                input.viewports.insert(
                    id,
                    ViewportInfo {
                        outer_rect: Some(desktop.bounds),
                        ..Default::default()
                    },
                );
            }
        }
        let mut output = ctx.run_ui(input, |ui| {
            Window::non_modal("编辑")
                .open(&mut open)
                .default_size([400., 200.])
                .show(ui.ctx(), |ui| {
                    assert_ne!(ui.ctx().viewport_id(), ViewportId::ROOT);
                    ui.label("隔离测试");
                    if ui.ctx().current_pass_index() == 0 {
                        ui.request_discard("test a second native layout pass");
                    }
                });
        });
        output.textures_delta.clear();
    };

    frame();
    assert_eq!(desktop.borrow().initial_position, Some(centered.min));
    frame();
    desktop.borrow_mut().bounds = moved;
    frame();
    assert!(!root.inner_rect.unwrap().intersects(moved));
    assert_eq!(desktop.borrow().initial_position, None);
    assert!(
        !desktop
            .borrow()
            .commands
            .iter()
            .any(|command| matches!(command, ViewportCommand::OuterPosition(_)))
    );
    desktop.borrow_mut().close = true;
    frame();
    assert!(!open);
}

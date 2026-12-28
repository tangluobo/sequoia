use super::*;

#[test]
fn connection_hover_uses_the_current_visible_rows_on_the_first_frame() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut app = TomatoApp::with_repository(
        &ctx,
        runtime,
        ConnectionFileRepository::new(root.path().join("connections.json")),
    );
    app.store.connections = (0..48)
        .map(|index| {
            let mut connection = Connection::new("SSH");
            connection.name = format!("Host {index}");
            connection
        })
        .collect();
    let frame = |app: &mut TomatoApp, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(240., 190.),
                )),
                events,
                ..Default::default()
            },
            |ui| app.connection_list(ui),
        );
        output.textures_delta.clear();
        output
    };
    let hover_rects = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == crate::theme::TREE_HOVER => {
                    Some(rect.rect.intersect(shape.clip_rect))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first = egui::pos2(95., 17.);
    let second = first + egui::vec2(0., crate::theme::TREE_ROW_HEIGHT);
    app.filter = "absent".into();
    let empty = frame(&mut app, vec![egui::Event::PointerMoved(first)]);
    assert!(hover_rects(&empty).is_empty());

    app.filter.clear();
    let revealed = frame(&mut app, vec![]);
    let hovered = hover_rects(&revealed);
    assert_eq!(
        hovered.len(),
        1,
        "highlight the newly visible row immediately"
    );
    assert!(hovered[0].contains(first));
    assert!(revealed.shapes.iter().any(|shape| matches!(
        &shape.shape, egui::Shape::Text(text) if text.galley.job.text == "Host 0"
    )));

    let moved = frame(&mut app, vec![egui::Event::PointerMoved(second)]);
    let hovered = hover_rects(&moved);
    assert_eq!(hovered.len(), 1);
    assert!(hovered[0].contains(second) && !hovered[0].contains(first));

    let mut scrolling = frame(
        &mut app,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., -6000.),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let mut reached_end = false;
    for _ in 0..24 {
        let hovered = hover_rects(&scrolling);
        assert_eq!(
            hovered.len(),
            1,
            "keep the highlight under a stationary pointer"
        );
        assert!(hovered[0].contains(second));
        if scrolling.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "Host 47" && shape.clip_rect.contains(text.pos))
        }) {
            reached_end = true;
            break;
        }
        scrolling = frame(&mut app, vec![]);
    }
    assert!(reached_end, "the test must scroll to new rows");
    assert!(hover_rects(&frame(&mut app, vec![egui::Event::PointerGone])).is_empty());
    Ok(())
}

#[test]
fn long_connection_tree_keeps_a_root_menu_before_and_after_scrolling() -> anyhow::Result<()> {
    use egui::{Event, Modifiers, PointerButton};
    let directory = tempfile::tempdir()?;
    let ctx = egui::Context::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut app = TomatoApp::with_repository(
        &ctx,
        runtime,
        ConnectionFileRepository::new(directory.path().join("connections.json")),
    );
    app.store.connections = (0..80)
        .map(|index| {
            let mut connection = Connection::new("SSH");
            connection.name = format!("Host {index}");
            connection
        })
        .collect();
    let frame = |app: &mut TomatoApp, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360., 240.),
                )),
                events,
                ..Default::default()
            },
            |ui| app.connection_list(ui),
        );
        output.textures_delta.clear();
        output
    };
    let label = |output: &egui::FullOutput, name: &str| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == name => {
                let center = text.pos + text.galley.size() / 2.;
                shape.clip_rect.contains(center).then_some(center)
            }
            _ => None,
        })
    };
    let pointer = |position, button, pressed| Event::PointerButton {
        pos: position,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for descending in [false, true] {
        let mut tree = frame(&mut app, vec![]);
        if descending {
            frame(&mut app, vec![Event::PointerMoved(egui::pos2(100., 80.))]);
            tree = frame(
                &mut app,
                vec![Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., -6000.),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                }],
            );
            for _ in 0..24 {
                if label(&tree, "Host 79").is_some() {
                    break;
                }
                tree = frame(&mut app, vec![]);
            }
        }
        assert!(label(&tree, if descending { "Host 79" } else { "Host 0" }).is_some());
        let footer = egui::pos2(100., 225.);
        frame(
            &mut app,
            vec![
                Event::PointerMoved(footer),
                pointer(footer, PointerButton::Secondary, true),
            ],
        );
        frame(
            &mut app,
            vec![pointer(footer, PointerButton::Secondary, false)],
        );
        let menu = frame(&mut app, vec![]);
        let create = label(&menu, "新建连接").expect("root creation entry in the footer menu");
        frame(
            &mut app,
            vec![
                Event::PointerMoved(create),
                pointer(create, PointerButton::Primary, true),
            ],
        );
        frame(
            &mut app,
            vec![pointer(create, PointerButton::Primary, false)],
        );
        assert_eq!(app.picker.take(), Some(0));
        assert!(app.picker_parent.is_none());
    }
    Ok(())
}

#[test]
fn connection_hover_stays_uniform_next_to_the_floating_scrollbar() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    for pixels_per_point in [1., 1.25, 1.5, 2.] {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let mut app = TomatoApp::with_repository(
            &ctx,
            runtime,
            ConnectionFileRepository::new(root.path().join("connections.json")),
        );
        app.store.connections = (0..24)
            .map(|index| {
                let mut connection = Connection::new("SSH");
                connection.name = format!("Host {index}");
                connection
            })
            .collect();
        let mut time = 0.;
        let mut frame = |point| {
            time += 0.1;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(240., 180.),
                )),
                events: vec![egui::Event::PointerMoved(point)],
                time: Some(time),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(pixels_per_point);
            let mut out = ctx.run_ui(input, |ui| app.connection_list(ui));
            out.textures_delta.clear();
            out.shapes
        };
        let row_point = egui::pos2(95., 17.);
        for _ in 0..4 {
            frame(row_point);
        }
        let shapes = frame(row_point);
        let (index, row_right) = shapes
            .iter()
            .enumerate()
            .find_map(|(index, clipped)| match &clipped.shape {
                egui::Shape::Rect(rect)
                    if rect.fill == crate::theme::TREE_HOVER && rect.rect.contains(row_point) =>
                {
                    Some((index, rect.rect.right().min(clipped.clip_rect.right())))
                }
                _ => None,
            })
            .expect("visible connection row hover");
        let edge = egui::pos2(row_right - 0.5 / pixels_per_point, row_point.y);
        let has_overlay = |shapes: &[egui::epaint::ClippedShape], point| {
            shapes.iter().any(|clipped| {
                clipped.clip_rect.contains(point)
                    && matches!(&clipped.shape, egui::Shape::Rect(rect)
                        if rect.fill.a() > 0 && rect.rect.contains(point) && rect.rect.width() <= 10.)
            })
        };
        assert!(
            !has_overlay(&shapes[index + 1..], edge),
            "the floating scrollbar tinted the hovered row at {pixels_per_point}x"
        );

        for _ in 0..4 {
            frame(edge);
        }
        assert!(
            has_overlay(&frame(edge), edge),
            "the scrollbar shows on direct hover"
        );
    }
    Ok(())
}

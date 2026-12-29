use super::*;

#[test]
fn filtered_tool_and_server_cards_hover_on_their_first_visible_frame() -> anyhow::Result<()> {
    let context = egui::Context::default();
    crate::theme::install(&context);
    let directory = tempfile::tempdir()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let mut app = TomatoApp::with_repository(
        &context,
        runtime,
        ConnectionFileRepository::new(directory.path().join("connections.json")),
    );
    let point = egui::pos2(110., theme::HEADER_HEIGHT + 24.);
    let frame = |app: &mut TomatoApp, events| {
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 240.),
                )),
                events,
                ..Default::default()
            },
            |ui| app.sidebar(ui),
        );
        output.textures_delta.clear();
        output
    };
    let hovered = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter(|shape| {
                shape.clip_rect.contains(point)
                    && matches!(&shape.shape, egui::Shape::Rect(rect)
                    if rect.fill == Color32::from_gray(245)
                    && rect.rect.contains(point)
                    && (rect.rect.height() - SIDEBAR_CARD_HEIGHT).abs() < 0.1)
            })
            .count()
    };

    app.section = 1;
    app.filter = "no tool has this name".into();
    assert_eq!(
        hovered(&frame(&mut app, vec![egui::Event::PointerMoved(point)])),
        0
    );
    // The pointer stays still while filtering brings a new card under it.
    app.filter = "JSON".into();
    assert_eq!(hovered(&frame(&mut app, vec![])), 1);

    // Changing modules replaces the list without waiting for another pointer move.
    app.switch_module(2);
    assert_eq!(hovered(&frame(&mut app, vec![])), 1);
    assert_eq!(
        hovered(&frame(
            &mut app,
            vec![egui::Event::PointerMoved(egui::pos2(400., point.y))]
        )),
        0
    );
    Ok(())
}

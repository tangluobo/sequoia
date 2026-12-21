use super::*;

#[test]
fn domain_and_dns_record_rows_use_connection_tree_colors() {
    for records in [false, true] {
        let ctx = egui::Context::default();
        let rows = [
            serde_json::json!({"domainName": "one.test", "rr": "one"}),
            serde_json::json!({"domainName": "two.test", "rr": "two"}),
        ];
        let mut active = Some(0);
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1120., 420.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let event = if records {
                        dns_records(ui, &rows, &mut active)
                    } else {
                        dns_domains(ui, &rows, &mut active)
                    };
                    assert!(event.is_none());
                },
            );
            output.textures_delta.clear();
            output.shapes
        };
        frame(vec![]);
        let visible = ctx
            .data(|data| {
                data.get_temp::<Vec<(usize, egui::Rect)>>(egui::Id::new(
                    "tomato-remote-visible-rows",
                ))
            })
            .unwrap();
        let selected = visible[0].1.center();
        let hovered = visible[1].1.center();
        let shapes = frame(vec![egui::Event::PointerMoved(hovered)]);
        for (point, color) in [
            (selected, crate::theme::TREE_SELECTED),
            (hovered, crate::theme::TREE_HOVER),
        ] {
            assert!(shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.rect.contains(point) && rect.fill == color)));
        }
    }
}

#[test]
fn dns_actions_stay_inside_regular_rows_and_keep_their_click_targets() {
    let ctx = egui::Context::default();
    let rows = [
        serde_json::json!({"rr": "first", "type": "CNAME", "ttl": 86400, "status": "ENABLE", "value": "long-record-value".repeat(20)}),
        serde_json::json!({"rr": "second", "certificateManaged": true}),
        serde_json::json!({"rr": "third"}),
    ];
    let mut active = None;
    let mut frame = |events| {
        let mut event = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1120., 420.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                ui.spacing_mut().button_padding = vec2(18., 12.);
                event = dns_records(ui, &rows, &mut active);
            },
        );
        output.textures_delta.clear();
        (output, event)
    };
    frame(vec![]);
    let (output, _) = frame(vec![]);
    let visible = ctx
        .data(|data| {
            data.get_temp::<Vec<(usize, egui::Rect)>>(egui::Id::new("tomato-remote-visible-rows"))
        })
        .unwrap();
    assert_eq!(visible.len(), rows.len());
    for pair in visible.windows(2) {
        assert_eq!(pair[0].1.height(), 36.);
        assert_eq!(pair[0].1.bottom(), pair[1].1.top());
    }
    let mut buttons = 0;
    let mut short_labels = 0;
    let mut manage = None;
    for clipped in output.shapes {
        let egui::Shape::Text(label) = clipped.shape else {
            continue;
        };
        if matches!(
            label.galley.job.text.as_str(),
            "CNAME" | "86400" | "DDNS" | "启用"
        ) {
            assert!(!label.galley.elided, "{:?}", label.galley.job.text);
            short_labels += 1;
        }
        if !matches!(
            label.galley.job.text.as_str(),
            "申请证书" | "证书管理" | "修改" | "删除"
        ) {
            continue;
        }
        let bounds = egui::Rect::from_min_size(label.pos, label.galley.size());
        assert_eq!(label.galley.rows.len(), 1);
        assert!(
            visible.iter().any(|(_, row)| row.contains_rect(bounds)),
            "{:?}",
            label.galley.job.text
        );
        if label.galley.job.text == "证书管理" {
            assert!(visible[1].1.contains_rect(bounds));
            manage = Some(bounds.center());
        }
        buttons += 1;
    }
    assert_eq!(buttons, 9);
    assert_eq!(short_labels, 4);
    let pos = manage.unwrap();
    frame(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        let (_, event) = frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
        if !pressed {
            assert_eq!(event, Some((1, "证书管理".into())));
        }
    }
}

#[test]
fn actual_multiple_rows_support_control_shift_select_all_and_secondary_click() {
    let ctx = egui::Context::default();
    let rows: Vec<_> = (0..8)
        .map(|i| serde_json::json!({"group":format!("group-{i}")}))
        .collect();
    let mut selection = Selection::default();
    let mut active = None;
    let mut frame = |mut events: Vec<egui::Event>, modifiers| {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(600., 500.),
                )),
                events,
                time: Some(ctx.input(|i| i.time) + 0.15),
                ..Default::default()
            },
            |ui| {
                multi_table(
                    ui,
                    &rows,
                    &mut active,
                    &[("消费者组", "group", 500.)],
                    30.,
                    &["删除消费者组"],
                    &mut selection,
                );
            },
        );
        output.textures_delta.clear();
        selection.rows.clone()
    };
    frame(vec![], egui::Modifiers::NONE);
    let visible = ctx
        .data(|d| {
            d.get_temp::<Vec<(usize, egui::Rect)>>(egui::Id::new("tomato-remote-visible-rows"))
        })
        .unwrap();
    let mut click = |index: usize, modifiers, button| {
        let pos = visible
            .iter()
            .find(|(i, _)| *i == index)
            .unwrap()
            .1
            .center();
        frame(vec![egui::Event::PointerMoved(pos)], modifiers);
        frame(
            vec![egui::Event::PointerButton {
                pos,
                button,
                pressed: true,
                modifiers,
            }],
            modifiers,
        );
        frame(
            vec![egui::Event::PointerButton {
                pos,
                button,
                pressed: false,
                modifiers,
            }],
            modifiers,
        )
    };
    assert_eq!(
        click(1, egui::Modifiers::NONE, egui::PointerButton::Primary),
        [1].into()
    );
    assert_eq!(
        click(3, egui::Modifiers::CTRL, egui::PointerButton::Primary),
        [1, 3].into()
    );
    assert_eq!(
        click(5, egui::Modifiers::SHIFT, egui::PointerButton::Primary),
        [3, 4, 5].into()
    );
    let selected = frame(
        vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
        egui::Modifiers::COMMAND,
    );
    assert_eq!(selected, (0..8).collect());
    let pos = visible[4].1.center();
    for pressed in [true, false] {
        assert_eq!(
            frame(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE
                    }
                ],
                egui::Modifiers::NONE
            ),
            (0..8).collect()
        );
    }
}

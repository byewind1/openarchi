#[test]
fn context_open_cancel_preserves_document_and_right_click_selects_target() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app) = setup();
        app.language = language;
        let id = app.host.document.editor.project.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(0., 0.),
                max: Point::new(2., 2.),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        app.host.document.editor.set_selection(vec![]);
        let original = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        let paths = vec![crate::screen_selection::SelectionPath {
            id,
            points: vec![
                Point::new(90., 90.),
                Point::new(150., 90.),
                Point::new(150., 150.),
                Point::new(90., 150.),
            ],
        }];
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 900.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    app.shortcuts(ui.ctx());
                    let response =
                        ui.allocate_rect(ui.available_rect_before_wrap(), Sense::click_and_drag());
                    app.canvas_context_menu(ui, &response, &paths, false);
                },
            );
            out.textures_delta.clear();
            out
        };
        frame(vec![]);
        for pressed in [true, false] {
            frame(vec![
                Event::PointerMoved(pos2(120., 120.)),
                Event::PointerButton {
                    pos: pos2(120., 120.),
                    button: PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        frame(vec![]);
        let output = frame(vec![]);
        assert!(text_center(&output.shapes, language.translate("Display Order")).is_some());
        frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        drop(frame);
        assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
        assert_eq!(app.host.document.editor.project, original);
        assert_eq!(app.host.document.editor.revision, revision);
        assert!(app.host.document.editor.undo.is_empty());
    }
}

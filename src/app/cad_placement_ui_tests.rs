fn cad_placement_fixture(
    language: UiLanguage,
    existing: bool,
    angle: f64,
) -> (Context, AtelierApp, PathBuf) {
    let ctx = Context::default();
    AtelierApp::style(&ctx);
    let mut app = AtelierApp::from_renderer(None, "CAD placement test".into());
    app.recovery_slot = None;
    app.host.document.editor = Editor::new(Project::default());
    app.language = language;
    if existing {
        app.new_worksheet().unwrap();
    }
    let root =
        std::env::temp_dir().join(format!("oa-cad-place-{}", storage::new_document_identity()));
    std::fs::create_dir(&root).unwrap();
    let file = root.join("survey.dxf");
    let mut dxf =
        "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n"
            .to_owned();
    for (a, b) in [
        ([505000., 4060000.], [515000., 4060000.]),
        ([515000., 4060000.], [515000., 4080000.]),
        ([515000., 4080000.], [505000., 4080000.]),
        ([505000., 4080000.], [505000., 4060000.]),
    ] {
        dxf.push_str(&format!(
            "0\nLINE\n8\nSurvey\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n",
            a[0], a[1], b[0], b[1]
        ));
    }
    dxf.push_str("0\nENDSEC\n0\nEOF\n");
    std::fs::write(&file, dxf).unwrap();
    let source = cad::prepare(&file, None, &root.join("cache")).unwrap();
    let image = cad::thumbnail(source.data.as_ref().unwrap(), 100, 100);
    let (tx, rx) = mpsc::channel();
    app.cad_ui.pending = Some((
        app.host.context(),
        app.host
            .document
            .editor
            .project
            .plan_options
            .active_worksheet,
        rx,
    ));
    tx.send(Ok((source, Some(image)))).unwrap();
    app.drawings_ui.manager = true;
    cad_plan_frame(&ctx, &mut app, vec![]);
    app.cad_ui.placement.as_mut().unwrap().transform.angle = angle;
    assert!(
        !app.drawings_ui.manager,
        "placement must reveal the canvas and complete preview"
    );
    for _ in 0..3 {
        cad_plan_frame(&ctx, &mut app, vec![]);
    }
    (ctx, app, root)
}
fn placement_key(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}
#[test]
fn cad_placement_confirm_only_previews_then_enter_places_lower_left_at_origin_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        for existing in [false, true] {
            let (ctx, mut app, root) = cad_placement_fixture(language, existing, 23.);
            assert!(app.cad_ui.placement.is_some());
            assert!(
                app.host
                    .document
                    .editor
                    .project
                    .drawings
                    .cad_sources
                    .is_empty()
            );
            assert!(
                app.host
                    .document
                    .editor
                    .project
                    .drawings
                    .cad_underlays
                    .is_empty()
            );
            let before = app.host.document.editor.project.clone();
            let undo = app.host.document.editor.undo.len();
            let p = &app.cad_ui.placement.as_ref().unwrap().transform;
            assert_eq!(p.anchor, [505000., 4060000.]);
            assert_eq!(p.metres_per_unit, 0.001);
            let out = cad_plan_frame(&ctx, &mut app, vec![]);
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Path(p) if p.points.len()==5 && (p.stroke.width-1.5).abs()<0.001)),"whole drawing preview frame");
            cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(pos2(760., 500.))]);
            assert_eq!(app.host.document.editor.project, before);
            cad_plan_frame(&ctx, &mut app, vec![placement_key(Key::Enter)]);
            assert!(
                app.cad_ui.placement.is_none(),
                "{}",
                app.host.document.editor.status
            );
            let u = &app.host.document.editor.project.drawings.cad_underlays[0];
            assert_eq!(u.transform.xy, Point::default());
            assert_eq!(u.transform.world([505000., 4060000.]), Point::default());
            assert_eq!(u.transform.angle, 23.);
            assert_eq!(app.host.document.editor.undo.len(), undo + 1);
            app.dispatch_edit("Undo");
            assert!(
                app.host
                    .document
                    .editor
                    .project
                    .drawings
                    .cad_underlays
                    .is_empty()
            );
            app.dispatch_edit("Redo");
            let file = root.join("placed.json");
            app.save_project_to(file.to_str().unwrap()).unwrap();
            assert_eq!(
                storage::load(&file).unwrap().drawings.cad_underlays,
                app.host.document.editor.project.drawings.cad_underlays
            );
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
#[test]
fn cad_placement_wheel_pan_and_box_zoom_never_place_but_fresh_click_does() {
    let (ctx, mut app, root) = cad_placement_fixture(UiLanguage::English, true, 0.);
    let before = app.host.document.editor.project.clone();
    let history = app.host.document.editor.undo.len();
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    let start = r.center() + vec2(120., 70.);
    let end = start + vec2(110., 60.);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            Event::PointerMoved(start),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: vec2(0., 100.),
                modifiers: Modifiers::NONE,
            },
        ],
    );
    for _ in 0..120 {
        cad_plan_frame(&ctx, &mut app, vec![]);
    }
    assert!(app.cad_ui.placement.is_some());
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::PointerButton {
            pos: start,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            delta: vec2(0., 40.),
            modifiers: Modifiers::NONE,
        }],
    );
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::PointerButton {
            pos: start,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    for _ in 0..120 {
        cad_plan_frame(&ctx, &mut app, vec![]);
    }
    assert!(
        app.cad_ui.placement.is_some(),
        "wheel between press and release must disarm placement"
    );
    assert_eq!(app.host.document.editor.project, before);
    // A left press which turns into navigation cannot be reused as a placement.
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            placement_key(Key::Space),
            Event::PointerButton {
                pos: start,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(end)]);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            Event::PointerButton {
                pos: end,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
            Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_eq!(app.host.document.editor.project, before);
    app.navigation_begin(viewport_navigation::Mode::Zoom);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            Event::PointerMoved(start),
            Event::PointerButton {
                pos: start,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(end)]);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::PointerButton {
            pos: end,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(app.host.document.editor.project, before);
    assert_eq!(app.host.document.editor.undo.len(), history);
    assert!(app.cad_ui.placement.is_some());
    let point = end + vec2(20., -50.);
    let expected = app.world(r, point);
    cad_plan_click(&ctx, &mut app, point);
    assert!(
        app.cad_ui.placement.is_none(),
        "fresh explicit click after navigation must place"
    );
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0]
            .transform
            .xy,
        expected
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn cad_placement_escape_scope_change_and_stale_model_never_import() {
    for scenario in 0..3 {
        let (ctx, mut app, root) = cad_placement_fixture(UiLanguage::English, true, 0.);
        match scenario {
            0 => {
                cad_plan_frame(&ctx, &mut app, vec![placement_key(Key::Escape)]);
            }
            1 => {
                app.host.document.editor.switch_worksheet(None);
                cad_plan_frame(&ctx, &mut app, vec![]);
            }
            _ => {
                app.host.document.editor.revision += 1;
                cad_plan_frame(&ctx, &mut app, vec![]);
            }
        }
        assert!(app.cad_ui.placement.is_none());
        assert!(
            app.host
                .document
                .editor
                .project
                .drawings
                .cad_sources
                .is_empty()
        );
        assert!(
            app.host
                .document
                .editor
                .project
                .drawings
                .cad_underlays
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn cad_placement_unconfirmed_preview_is_excluded_from_live_recovery() {
    let (ctx, mut app, root) = cad_placement_fixture(UiLanguage::English, true, 0.);
    app.persist_trace_state(true);
    // Confirmed display settings changed the revision; prepare again at the new baseline.
    app.cad_ui.placement.as_mut().unwrap().context = app.host.context();
    app.host.document.editor.project.name = "Unsaved project".into();
    app.initialize_recovery(&root.join("recovery"));
    cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(pos2(730., 500.))]);
    app.finish_recovery_write(true);
    let path = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
    let saved = storage::load(&path).unwrap();
    assert!(saved.drawings.cad_sources.is_empty());
    assert!(saved.drawings.cad_underlays.is_empty());
    assert_eq!(saved.drawings.worksheets.len(), 1);
    assert!(app.cad_ui.placement.is_some());
    cad_plan_frame(&ctx, &mut app, vec![placement_key(Key::Enter)]);
    app.finish_recovery_write(true);
    assert_eq!(
        storage::load(&path).unwrap().drawings.cad_underlays.len(),
        1
    );
    app.recovery_slot = None;
    std::fs::remove_dir_all(root).unwrap();
}

mod drawing_lifecycle {
    use super::*;
    use crate::drawing_input::DrawingMethod as M;
    use crate::roof::RoofGeometryMethod as R;
    use crate::slab_creation::SlabGeometryMethod as S;

    #[test]
    fn drawing_lifecycle_escape_all_tools_empty_active_invalid_repeated_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for tool in [
                Tool::ConceptMass,
                Tool::Zone,
                Tool::Roof,
                Tool::Beam,
                Tool::Column,
                Tool::Marquee,
                Tool::Wall,
                Tool::Slab,
                Tool::Stair,
                Tool::Polyline,
                Tool::Door,
                Tool::Window,
            ] {
                let (ctx, mut app) = setup();
                app.language = language;
                shortcut_test_wall(&mut app);
                app.host.document.editor.move_selection(Point::new(1., 0.));
                app.host.document.editor.undo();
                let before = app.host.document.editor.project.clone();
                let revision = app.host.document.editor.revision;
                let redo = app.host.document.editor.redo.len();
                let selection = app.host.document.editor.selection_ids();
                app.host.document.editor.column_two_click = true;
                app.host.document.editor.concept_mass_height = 8.25;
                for phase in 0..3 {
                    app.host.document.editor.set_tool(tool);
                    if phase > 0 && !matches!(tool, Tool::Door | Tool::Window | Tool::Marquee) {
                        click(&ctx, &mut app, pos2(300., 300.));
                    }
                    if phase > 0 && tool == Tool::Marquee {
                        app.marquee_points = vec![Point::new(0., 0.)];
                        app.marquee_3d_points = vec![Pos2::ZERO];
                    }
                    if phase == 2 {
                        app.host.document.editor.click(Point::new(f64::NAN, 0.), 0.);
                    }
                    let drawing = app.host.document.editor.drawing_input_started()
                        || !app.marquee_points.is_empty();
                    app.tracker_locked = true;
                    plan_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
                    assert_eq!(
                        app.host.document.editor.tool,
                        if drawing { tool } else { Tool::Select },
                        "{language:?} {tool:?} phase={phase}"
                    );
                    assert!(!app.host.document.editor.model_input_active());
                    assert!(app.marquee_points.is_empty());
                    assert!(app.marquee_3d_points.is_empty());
                    assert!(!app.tracker_locked);
                    if drawing {
                        // Cancellation leaves an idle tool. The next press exits it,
                        // without clearing selected committed elements on that press.
                        plan_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
                        assert_eq!(app.host.document.editor.tool, Tool::Select);
                    }
                    let e = &app.host.document.editor;
                    assert_eq!(e.concept_mass_height, 8.25);
                    assert!(e.project == before, "project changed {tool:?}");
                    assert_eq!(e.revision, revision);
                    assert_eq!(e.selection_ids(), selection);
                    assert_eq!(e.redo.len(), redo);
                }
            }
        }
    }

    #[test]
    fn drawing_lifecycle_completed_escape_selects_without_model_or_history_changes_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for tool in [
                Tool::ConceptMass,
                Tool::Zone,
                Tool::Roof,
                Tool::Beam,
                Tool::Column,
                Tool::Wall,
                Tool::Slab,
                Tool::Stair,
                Tool::Polyline,
                Tool::Door,
                Tool::Window,
            ] {
                let (ctx, mut app) = setup();
                app.language = language;
                let e = &mut app.host.document.editor;
                if matches!(tool, Tool::Door | Tool::Window) {
                    e.place_wall_segments(vec![(Point::new(0., -3.), Point::new(8., -3.))])
                        .unwrap();
                }
                let count = e.project.elements.len();
                e.set_tool(tool);
                match tool {
                    Tool::Roof => {
                        for p in [
                            Point::new(0., 0.),
                            Point::new(8., 0.),
                            Point::new(0., 2.),
                            Point::new(0., 1.),
                            Point::new(4., 4.),
                        ] {
                            e.click(p, 0.001);
                        }
                    }
                    Tool::Door | Tool::Window => e.click(Point::new(4., -3.), 0.1),
                    Tool::Column => e.click(Point::new(1., 1.), 0.001),
                    _ => {
                        e.click(Point::new(0., 0.), 0.001);
                        e.click(Point::new(4.8, 3.), 0.001);
                        if tool == Tool::Polyline {
                            e.finish_polyline(None).unwrap();
                        }
                    }
                }
                assert_eq!(
                    e.project.elements.len(),
                    count + 1,
                    "{tool:?}: {}",
                    e.status
                );
                assert!(!e.drawing_input_started(), "finished {tool:?}");
                let result = e.project.clone();
                let revision = e.revision;
                let history = e.undo.len();
                let selected = e.selection_ids();
                plan_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
                let e = &mut app.host.document.editor;
                assert_eq!(e.tool, Tool::Select);
                assert!(
                    e.project == result,
                    "completed geometry must survive Esc {tool:?}"
                );
                assert_eq!(e.revision, revision);
                assert_eq!(e.undo.len(), history);
                assert_eq!(e.selection_ids(), selected);
                e.undo();
                assert_eq!(e.project.elements.len(), count);
                e.redo();
                assert!(e.project == result);
            }
        }
    }

    #[test]
    fn drawing_lifecycle_empty_polygon_container_is_idle_but_roof_pivot_is_drawing() {
        let (ctx, mut app) = setup();
        app.host.document.editor.set_tool(Tool::Slab);
        app.host.document.editor.begin_slab_polygon().unwrap();
        assert!(!app.host.document.editor.drawing_input_started());
        plan_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert_eq!(app.host.document.editor.tool, Tool::Select);
        app.host.document.editor.set_tool(Tool::Roof);
        for p in [Point::new(0., 0.), Point::new(8., 0.), Point::new(0., 2.)] {
            app.host.document.editor.click(p, 0.001);
        }
        app.host.document.editor.begin_roof_polygon().unwrap();
        assert!(
            app.host
                .document
                .editor
                .roof_polygon_draft()
                .unwrap()
                .points()
                .is_empty()
        );
        assert!(app.host.document.editor.drawing_input_started());
        plan_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert_eq!(app.host.document.editor.tool, Tool::Roof);
        plan_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert_eq!(app.host.document.editor.tool, Tool::Select);
    }

    fn mode(app: &mut AtelierApp, method: M) {
        app.change_drawing_method(method);
    }
    fn nodes(app: &AtelierApp) -> Vec<Point> {
        let e = &app.host.document.editor;
        match e.tool {
            Tool::Wall => e.wall_points.clone(),
            Tool::Slab => e
                .slab_polygon_draft()
                .map(|d| d.points().to_vec())
                .unwrap_or_default(),
            Tool::Roof => e
                .roof_polygon_draft()
                .map(|d| d.points().to_vec())
                .unwrap_or_default(),
            _ => e.polyline_points.clone(),
        }
    }

    #[test]
    fn drawing_lifecycle_real_method_buttons_preserve_origin_and_polygon_nodes_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for tool in [
                Tool::ConceptMass,
                Tool::Zone,
                Tool::Slab,
                Tool::Roof,
                Tool::Wall,
            ] {
                let (ctx, mut app) = setup();
                app.language = language;
                app.host.document.editor.set_tool(tool);
                app.host.document.editor.snap = false;
                let polygon = match tool {
                    Tool::Slab => M::Slab(S::Polygonal),
                    Tool::Roof => M::Roof(R::Polygonal),
                    Tool::Wall => M::Wall(WallGeometryMethod::Polygonal),
                    _ => M::Boundary(true),
                };
                mode(&mut app, polygon);
                if tool == Tool::Roof {
                    for p in [Point::new(-4., 0.), Point::new(4., 0.), Point::new(0., 3.)] {
                        app.host.document.editor.click(p, 0.001);
                    }
                }
                for p in [
                    Point::new(0.123456789, 1.234567891),
                    Point::new(5., 1.),
                    Point::new(5., 5.),
                ] {
                    app.host.document.editor.click(p, 0.001);
                }
                let abc = nodes(&app);
                assert_eq!(abc.len(), 3, "{tool:?}");
                let before = app.host.document.editor.project.clone();
                let rev = app.host.document.editor.revision;
                let precise = app
                    .host
                    .document
                    .editor
                    .slab_polygon_draft()
                    .map(|d| d.precise_points().to_vec());
                for _ in 0..3 {
                    layers_frame_output(&ctx, &mut app, vec![]);
                }
                app.tracker_locked = true;
                let out = layers_frame_output(&ctx, &mut app, vec![]);
                let at = text_center(&out.shapes, language.translate("Rectangular"))
                    .expect("real enabled method button");
                layers_click(&ctx, &mut app, at);
                assert_eq!(app.host.document.editor.anchor, Some(abc[0]), "{tool:?}");
                assert!(!app.tracker_locked);
                assert!(
                    nodes(&app).is_empty(),
                    "inactive polygon must not drive preview/commit"
                );
                assert_eq!(app.host.document.editor.project, before);
                assert_eq!(app.host.document.editor.revision, rev);
                let out = layers_frame_output(&ctx, &mut app, vec![]);
                let at = text_center(&out.shapes, language.translate("Polygonal"))
                    .expect("return method button");
                layers_click(&ctx, &mut app, at);
                assert_eq!(nodes(&app), abc, "{tool:?}");
                if let Some(exact) = precise {
                    assert_eq!(
                        app.host
                            .document
                            .editor
                            .slab_polygon_draft()
                            .unwrap()
                            .precise_points(),
                        exact
                    );
                }
                assert_eq!(app.host.document.editor.project, before);
                assert_eq!(app.host.document.editor.revision, rev);
                layers_frame_output(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
                assert_eq!(app.host.document.editor.tool, tool);
                assert!(!app.host.document.editor.model_input_active());
                // A mode round trip after cancellation cannot revive ABC.
                let rect = match tool {
                    Tool::Slab => M::Slab(S::Rectangular),
                    Tool::Roof => M::Roof(R::Rectangular),
                    Tool::Wall => M::Wall(WallGeometryMethod::Rectangular),
                    _ => M::Boundary(false),
                };
                mode(&mut app, rect);
                mode(&mut app, polygon);
                assert!(nodes(&app).is_empty());
            }
        }
    }

    #[test]
    fn drawing_lifecycle_switched_rectangle_commits_once_and_never_revives_old_input() {
        for tool in [
            Tool::ConceptMass,
            Tool::Zone,
            Tool::Slab,
            Tool::Roof,
            Tool::Wall,
        ] {
            let (_, mut app) = setup();
            app.host.document.editor.set_tool(tool);
            let (polygon, rectangle) = match tool {
                Tool::Slab => (M::Slab(S::Polygonal), M::Slab(S::Rectangular)),
                Tool::Roof => (M::Roof(R::Polygonal), M::Roof(R::Rectangular)),
                Tool::Wall => (
                    M::Wall(WallGeometryMethod::Polygonal),
                    M::Wall(WallGeometryMethod::Rectangular),
                ),
                _ => (M::Boundary(true), M::Boundary(false)),
            };
            mode(&mut app, polygon);
            if tool == Tool::Roof {
                for p in [Point::new(-4., 0.), Point::new(4., 0.), Point::new(0., 3.)] {
                    app.host.document.editor.click(p, 0.001);
                }
            }
            let before = app.host.document.editor.project.clone();
            for p in [Point::new(0., 1.), Point::new(3., 1.), Point::new(3., 3.)] {
                app.host.document.editor.click(p, 0.001);
            }
            mode(&mut app, rectangle);
            app.host.document.editor.click(Point::new(6., 5.), 0.001);
            let result = app.host.document.editor.project.clone();
            assert_ne!(result, before, "{tool:?}");
            assert_eq!(app.host.document.editor.undo.len(), 1, "{tool:?}");
            assert!(!app.host.document.editor.model_input_active());
            mode(&mut app, polygon);
            assert!(
                nodes(&app).is_empty(),
                "completion clears suspended input {tool:?}"
            );
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.host.document.editor.redo();
            assert_eq!(app.host.document.editor.project, result);
            let path = std::env::temp_dir().join(format!(
                "oa-drawing-lifecycle-{}-{tool:?}.json",
                std::process::id()
            ));
            storage::save(&result, &path).unwrap();
            assert_eq!(storage::load(&path).unwrap(), result);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn drawing_lifecycle_beam_column_and_roof_shared_phases_switch_without_commit() {
        let (_, mut app) = setup();
        app.host.document.editor.set_tool(Tool::Beam);
        let p = Point::new(2., 3.);
        app.host.document.editor.click(p, 0.);
        mode(
            &mut app,
            M::Beam(crate::beam_creation::BeamGeometryMethod::CenterRadius),
        );
        assert_eq!(app.host.document.editor.beam_arc_draft.unwrap().center(), p);
        app.host.document.editor.click(Point::new(5., 3.), 0.);
        let arc = app.host.document.editor.beam_arc_draft;
        mode(
            &mut app,
            M::Beam(crate::beam_creation::BeamGeometryMethod::Single),
        );
        assert_eq!(app.host.document.editor.anchor, Some(p));
        mode(
            &mut app,
            M::Beam(crate::beam_creation::BeamGeometryMethod::CenterRadius),
        );
        assert_eq!(app.host.document.editor.beam_arc_draft, arc);
        app.host.document.editor.set_tool(Tool::Column);
        mode(&mut app, M::Column(true));
        app.host.document.editor.click(p, 0.);
        mode(&mut app, M::Column(false));
        mode(&mut app, M::Column(true));
        assert_eq!(app.host.document.editor.anchor, Some(p));
        app.host.document.editor.set_tool(Tool::Roof);
        app.host.document.editor.click(p, 0.);
        mode(&mut app, M::Roof(R::Rectangular));
        app.host.document.editor.click(Point::new(5., 3.), 0.);
        mode(&mut app, M::Roof(R::Polygonal));
        assert!(matches!(
            app.host.document.editor.roof_draft,
            Some(crate::roof::RoofDraft::RiseSide { .. })
        ));
        assert!(app.host.document.editor.project.elements.is_empty());
        assert!(app.host.document.editor.undo.is_empty());
    }
    #[test]
    fn drawing_lifecycle_text_and_ime_escape_leave_accepted_points_unchanged() {
        let (ctx, mut app) = setup();
        app.host.document.editor.set_tool(Tool::Polyline);
        app.host.document.editor.click(Point::new(1., 1.), 0.);
        let points = app.host.document.editor.polyline_points.clone();
        let mut text = "123".to_owned();
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            ui.add(TextEdit::singleline(&mut text).id(Id::new("drawing.escape.field")))
                .request_focus();
        });
        out.textures_delta.clear();
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            ui.add(TextEdit::singleline(&mut text).id(Id::new("drawing.escape.field")));
            AtelierApp::remember_drawing_text_focus(ui.ctx());
        });
        out.textures_delta.clear();
        assert!(ctx.text_edit_focused());
        let mut out = ctx.run_ui(
            RawInput {
                events: vec![key(Key::Escape, Modifiers::NONE)],
                ..Default::default()
            },
            |ui| {
                app.shortcuts(ui.ctx());
                ui.add(TextEdit::singleline(&mut text).id(Id::new("drawing.escape.field")));
            },
        );
        out.textures_delta.clear();
        assert_eq!(app.host.document.editor.polyline_points, points);
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        // An actual IME preedit frame followed by Escape owns cancellation.
        plan_frame(
            &ctx,
            &mut app,
            vec![
                Event::Ime(egui::ImeEvent::Preedit {
                    text: "zhong".into(),
                    active_range_chars: None,
                }),
                key(Key::Escape, Modifiers::NONE),
            ],
        );
        assert_eq!(app.host.document.editor.polyline_points, points);
        assert_eq!(app.host.document.editor.tool, Tool::Polyline);
    }

    #[test]
    #[ignore = "requires OPENARCHI_BACKTRACK_CASES and OPENARCHI_BACKTRACK_OUTPUT"]
    fn drawing_lifecycle_local_cases_switch_cancel_finish_undo_and_reopen() {
        let paths: Vec<PathBuf> =
            serde_json::from_str(&std::env::var("OPENARCHI_BACKTRACK_CASES").unwrap()).unwrap();
        let output = PathBuf::from(std::env::var("OPENARCHI_BACKTRACK_OUTPUT").unwrap());
        std::fs::create_dir_all(&output).unwrap();
        for (index, source) in paths.iter().enumerate() {
            for tool in [Tool::ConceptMass, Tool::Zone, Tool::Slab, Tool::Wall] {
                let (ctx, mut app) = setup();
                app.project_open.choices.push_back(Some(source.clone()));
                layers_frame_output(&ctx, &mut app, vec![key(Key::O, Modifiers::COMMAND)]);
                layers_frame_output(&ctx, &mut app, vec![]);
                assert!(app.path_confirmed);
                if let Some(task) = app.host.document.editor.project.design_process.task() {
                    let baseline = task.baseline_option;
                    app.activate_process_option(Some(baseline)).unwrap();
                }
                app.host.document.editor.set_tool(tool);
                let before = app.host.document.editor.project.clone();
                let history = app.host.document.editor.undo.len();
                let (poly, rect) = match tool {
                    Tool::Slab => (M::Slab(S::Polygonal), M::Slab(S::Rectangular)),
                    Tool::Wall => (
                        M::Wall(WallGeometryMethod::Polygonal),
                        M::Wall(WallGeometryMethod::Rectangular),
                    ),
                    _ => (M::Boundary(true), M::Boundary(false)),
                };
                mode(&mut app, poly);
                for p in [
                    Point::new(1000., 1000.),
                    Point::new(1004., 1000.),
                    Point::new(1004., 1003.),
                ] {
                    app.host.document.editor.click(p, 0.001);
                }
                let accepted = nodes(&app);
                mode(&mut app, rect);
                mode(&mut app, poly);
                assert_eq!(nodes(&app), accepted);
                plan_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
                assert_eq!(app.host.document.editor.tool, tool);
                assert_eq!(app.host.document.editor.project, before);
                assert_eq!(app.host.document.editor.undo.len(), history);
                mode(&mut app, rect);
                app.host
                    .document
                    .editor
                    .click(Point::new(1000., 1000.), 0.001);
                app.host
                    .document
                    .editor
                    .click(Point::new(1006., 1005.), 0.001);
                let result = app.host.document.editor.project.clone();
                assert_ne!(result, before);
                assert_eq!(app.host.document.editor.undo.len(), history + 1);
                plan_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
                assert_eq!(app.host.document.editor.tool, Tool::Select);
                assert!(app.host.document.editor.project == result);
                app.host.document.editor.undo();
                assert_eq!(app.host.document.editor.project, before);
                app.host.document.editor.redo();
                assert_eq!(app.host.document.editor.project, result);
                let path = output.join(format!("case-{index}-{tool:?}.openarchi.json"));
                storage::save(&result, &path).unwrap();
                let reopened = storage::load(&path).unwrap();
                let mut expected = serde_json::to_value(&result).unwrap();
                fn relocate(v: &mut serde_json::Value, old: &str, new: &str) {
                    match v {
                        serde_json::Value::String(s) if s.starts_with(old) => {
                            *s = format!("{new}{}", &s[old.len()..])
                        }
                        serde_json::Value::Array(a) => {
                            for v in a {
                                relocate(v, old, new);
                            }
                        }
                        serde_json::Value::Object(o) => {
                            for v in o.values_mut() {
                                relocate(v, old, new);
                            }
                        }
                        _ => {}
                    }
                }
                // Save As rebinds the verified asset sidecar paths. Every
                // other field, including all source/DWG/worksheet data, must match.
                relocate(
                    &mut expected,
                    &format!("{}.assets/", source.display()),
                    &format!("{}.assets/", path.display()),
                );
                assert!(
                    serde_json::to_value(&reopened).unwrap() == expected,
                    "case {index} {tool:?}: mismatch beyond asset relocation"
                );
            }
        }
    }
}

mod mass_edit_completion {
    use super::super::wall_node_ui::WallPetCommand as C;
    use super::*;
    fn frame(ctx: &Context, app: &mut AtelierApp, model: bool, events: Vec<Event>) -> FullOutput {
        let events = discrete_key_events(ctx, events);
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
            events,
            ..Default::default()
        };
        app.mass_panel_raw_input(&mut input);
        let mut out = ctx.run_ui(input, |ui| {
            app.shortcuts(ui.ctx());
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                if model {
                    app.model_view(ui)
                } else {
                    app.plan(ui)
                }
            });
        });
        out.textures_delta.clear();
        out
    }
    fn tap(ctx: &Context, app: &mut AtelierApp, model: bool, at: Pos2) {
        frame(ctx, app, model, vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                model,
                vec![
                    Event::PointerMoved(at),
                    Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    }
    fn fixture(language: UiLanguage) -> (Context, AtelierApp, u64) {
        let (ctx, mut app) = setup();
        app.language = language;
        let mut editor = Editor::new(Project::default());
        let id = editor
            .place_concept_mass(crate::concept_mass::ConceptMassSpec {
                outline: vec![
                    Point::new(0., 0.),
                    Point::new(8., 0.),
                    Point::new(8., 6.),
                    Point::new(0., 6.),
                ],
                height: 6.,
                bottom_offset: 1.25,
                ..Default::default()
            })
            .unwrap();
        editor.set_tool(Tool::Select);
        editor.undo.clear();
        app.host.document.editor = editor;
        app.plan_center = Point::new(4., 3.);
        app.plan_scale = 40.;
        app.camera.target = glam::DVec3::new(4., 3., 3.);
        app.camera.span = 25.;
        (ctx, app, id)
    }
    fn pet(ctx: &Context, app: &mut AtelierApp, model: bool, c: C) {
        for _ in 0..3 {
            frame(ctx, app, model, vec![]);
        }
        let r = ctx
            .data(|d| d.get_temp::<Rect>(Id::new(("wall_pet", c as u8))))
            .unwrap_or_else(|| {
                panic!(
                    "missing {c:?} model={model} current={:?} status={}",
                    app.wall_insert.as_ref().map(|e| e.command),
                    app.host.document.editor.status
                )
            });
        tap(ctx, app, model, r.center());
        if c == C::InsertArcNode {
            assert!(
                app.wall_insert.is_none(),
                "{}",
                app.host.document.editor.status
            );
        } else {
            assert_eq!(app.wall_insert.as_ref().unwrap().command, c);
        }
    }
    #[test]
    fn mass_edit_2d_3d_curve_palette_preview_cancel_history_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for model in [false, true] {
                let (ctx, mut app, _) = fixture(language);
                for _ in 0..3 {
                    frame(&ctx, &mut app, model, vec![]);
                }
                let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
                let screen = |app: &AtelierApp, p: Point| {
                    if model {
                        app.wall_project_point(r, p, 7.25).unwrap()
                    } else {
                        app.screen(r, p)
                    }
                };
                let edge = screen(&app, Point::new(4., 0.));
                let before = app.host.document.editor.project.clone();
                tap(&ctx, &mut app, model, edge);
                assert!(
                    app.wall_insert.is_some(),
                    "{model} {edge:?}: {}",
                    app.host.document.editor.status
                );
                for command in [
                    C::Curve,
                    C::Tangent,
                    C::OffsetEdge,
                    C::OffsetAll,
                    C::AddPolygon,
                    C::SubtractPolygon,
                    C::Drag,
                    C::Rotate,
                    C::Mirror,
                    C::Elevate,
                    C::Multiply,
                    C::InsertNode,
                ] {
                    pet(&ctx, &mut app, model, command);
                    assert_eq!(app.host.document.editor.project, before);
                }
                pet(&ctx, &mut app, model, C::Curve);
                let at = screen(&app, Point::new(4., -2.));
                frame(&ctx, &mut app, model, vec![Event::PointerMoved(at)]);
                assert_eq!(app.host.document.editor.project, before);
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![key(Key::Escape, Modifiers::NONE)],
                );
                assert!(app.wall_insert.is_none());
                assert_eq!(app.host.document.editor.project, before);
                tap(&ctx, &mut app, model, edge);
                pet(&ctx, &mut app, model, C::Curve);
                frame(&ctx, &mut app, model, vec![Event::PointerMoved(at)]);
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![key(Key::Enter, Modifiers::NONE)],
                );
                assert!(
                    app.wall_insert.is_none(),
                    "{}",
                    app.host.document.editor.status
                );
                let after = app.host.document.editor.project.clone();
                assert_ne!(after, before);
                assert_eq!(app.host.document.editor.undo.len(), 1);
                let Shape::ConceptMass { spec } = &after.elements[0].shape else {
                    panic!()
                };
                assert!(spec.arcs[0].is_some());
                assert!((spec.arcs[0].unwrap().radius - 5.).abs() < 1e-4);
                app.host.document.editor.undo();
                assert_eq!(app.host.document.editor.project, before);
                app.host.document.editor.redo();
                assert_eq!(app.host.document.editor.project, after);
                // The curved segment itself is pickable and exposes exact-arc insertion.
                for _ in 0..3 {
                    frame(&ctx, &mut app, model, vec![]);
                }
                tap(&ctx, &mut app, model, at);
                if app.wall_insert.is_none() {
                    tap(&ctx, &mut app, model, at);
                }
                pet(&ctx, &mut app, model, C::InsertArcNode);
                assert_ne!(app.host.document.editor.project, after);
                app.host.document.editor.undo();
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![key(Key::Escape, Modifiers::NONE)],
                );
                assert_eq!(app.host.document.editor.project, after);
                let bytes =
                    crate::model::ModelAdapter::export(&storage::JsonAdapter, &after).unwrap();
                assert_eq!(
                    crate::model::ModelAdapter::import(&storage::JsonAdapter, &bytes).unwrap(),
                    after
                );
            }
        }
    }
    #[test]
    fn mass_insert_then_offset_edge_constrains_normal_and_signed_numeric_2d_3d() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for model in [false, true] {
                let (ctx, mut app, id) = fixture(language);
                let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
                for _ in 0..3 {
                    frame(&ctx, &mut app, model, vec![]);
                }
                let screen = |app: &AtelierApp, p: Point| {
                    if model {
                        app.wall_project_point(r, p, 7.25).unwrap()
                    } else {
                        app.screen(r, p)
                    }
                };
                let edge = screen(&app, Point::new(4., 0.)) + vec2(0., 2.);
                tap(&ctx, &mut app, model, edge);
                pet(&ctx, &mut app, model, C::InsertNode);
                // The insertion anchor stays on the authored edge when the palette owns the pointer.
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![key(Key::Enter, Modifiers::NONE)],
                );
                assert!(
                    app.wall_insert.is_none(),
                    "{}",
                    app.host.document.editor.status
                );
                let inserted = app.host.document.editor.project.clone();
                let Shape::ConceptMass { spec } = &inserted.elements[0].shape else {
                    panic!()
                };
                assert_eq!(spec.outline.len(), 5);
                assert!(
                    spec.outline[1].y.abs() < 1e-10,
                    "pixel insertion {model}: {:?}",
                    spec.outline
                );
                let edge = screen(&app, Point::new(2., 0.));
                tap(&ctx, &mut app, model, edge);
                pet(&ctx, &mut app, model, C::OffsetEdge);
                let at = screen(&app, Point::new(3., -2.));
                frame(&ctx, &mut app, model, vec![Event::PointerMoved(at)]);
                assert_eq!(app.host.document.editor.project, inserted);
                for _ in 0..3 {
                    frame(&ctx, &mut app, model, vec![]);
                }
                let field = ctx
                    .data(|d| d.get_temp::<Rect>(Id::new("wall_pet_distance")))
                    .unwrap();
                tap(&ctx, &mut app, model, field.center());
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![key(Key::A, Modifiers::COMMAND), Event::Text("-0.5".into())],
                );
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![key(Key::Enter, Modifiers::NONE)],
                );
                assert!(
                    app.wall_insert.is_none(),
                    "{model}: {}",
                    app.host.document.editor.status
                );
                let changed = app.host.document.editor.project.clone();
                let source = &inserted.elements[0];
                let expected = crate::concept_mass::pushed_face(
                    source,
                    crate::concept_mass::MassFace::Side(0),
                    glam::DVec3::new(2., 0., 7.25),
                    -0.5,
                )
                .unwrap();
                assert_eq!(changed.elements[0], expected, "{model}");
                assert_eq!(changed.elements[0].id, id);
                app.host.document.editor.undo();
                assert_eq!(app.host.document.editor.project, inserted);
                app.host.document.editor.redo();
                assert_eq!(app.host.document.editor.project, changed);
                // Fresh picking uses the post-offset side indices and still opens the shared palette.
                for _ in 0..3 {
                    frame(&ctx, &mut app, model, vec![]);
                }
                let edge = screen(&app, Point::new(1., 0.5));
                // Redo deliberately clears selection. Select the updated mass before editing.
                tap(&ctx, &mut app, model, edge);
                assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
                tap(&ctx, &mut app, model, edge);
                assert!(
                    app.wall_insert.is_some(),
                    "repick {model} {edge:?}: {}",
                    app.host.document.editor.status
                );
                pet(&ctx, &mut app, model, C::OffsetEdge);
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![key(Key::Escape, Modifiers::NONE)],
                );
                assert_eq!(app.host.document.editor.project, changed);
            }
        }
    }
    #[test]
    fn mass_edge_hover_local_vertical_and_horizontal_model_numeric_history_bilingual() {
        use crate::concept_mass::deformation::control_points;
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id) = fixture(language);
            let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            let source = app.host.document.editor.project.clone();
            let edge = app.wall_project_point(r, Point::new(4., 0.), 7.25).unwrap();
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(edge)]);
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            assert!(app.wall_insert.is_none());
            assert_eq!(app.host.document.editor.project, source);
            assert!(app.host.document.editor.undo.is_empty());
            let button = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_edge_vertical")))
                .expect("vertical hover button");
            tap(&ctx, &mut app, true, button.center());
            assert_eq!(
                app.wall_insert.as_ref().unwrap().command,
                C::MassEdgeVertical
            );
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            let field = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("wall_pet_distance")))
                .unwrap();
            tap(&ctx, &mut app, true, field.center());
            frame(
                &ctx,
                &mut app,
                true,
                vec![key(Key::A, Modifiers::COMMAND), Event::Text("2".into())],
            );
            frame(&ctx, &mut app, true, vec![key(Key::Enter, Modifiers::NONE)]);
            assert!(
                app.wall_insert.is_none(),
                "{}",
                app.host.document.editor.status
            );
            let raised = app.host.document.editor.project.clone();
            let Shape::ConceptMass { spec } = &raised.elements[0].shape else {
                panic!()
            };
            let points = control_points(spec, 0.);
            assert_eq!(points[0][0].z, 1.25);
            assert_eq!(points[0][1].z, 9.25);
            assert_eq!(points[2][1].z, 7.25);
            assert_eq!(spec.envelope_height(), 8.);
            assert_eq!(app.host.document.editor.undo.len(), 1);
            // Pick the real, moved upper edge, not the old reference plane.
            let edge = app.wall_project_point(r, Point::new(4., 0.), 9.25).unwrap();
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(edge)]);
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            let button = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_edge_horizontal")))
                .expect("horizontal hover button");
            tap(&ctx, &mut app, true, button.center());
            assert_eq!(
                app.wall_insert.as_ref().unwrap().command,
                C::MassEdgeHorizontal
            );
            let moved = app
                .wall_project_point(r, Point::new(4., -1.), 9.25)
                .unwrap();
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(moved)]);
            frame(&ctx, &mut app, true, vec![key(Key::Enter, Modifiers::NONE)]);
            assert!(
                app.wall_insert.is_none(),
                "{}",
                app.host.document.editor.status
            );
            let changed = app.host.document.editor.project.clone();
            let Shape::ConceptMass { spec } = &changed.elements[0].shape else {
                panic!()
            };
            let points = control_points(spec, 0.);
            assert!(points[0][1].y < -0.5, "{:?}", points[0]);
            assert_eq!(points[0][0].y, 0.);
            assert_eq!(points[0][1].z, 9.25);
            assert_eq!(points[2][1], glam::DVec3::new(8., 6., 7.25));
            // Re-insert on the actual moved edge and keep its real elevation.
            let insertion = app
                .wall_project_point(
                    r,
                    Point::new(
                        (points[0][1].x + points[1][1].x) * 0.5,
                        (points[0][1].y + points[1][1].y) * 0.5,
                    ),
                    9.25,
                )
                .unwrap();
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![Event::PointerMoved(insertion)]);
            }
            tap(&ctx, &mut app, true, insertion);
            assert_eq!(app.wall_insert.as_ref().unwrap().command, C::InsertNode);
            frame(&ctx, &mut app, true, vec![key(Key::Enter, Modifiers::NONE)]);
            assert!(
                app.wall_insert.is_none(),
                "{}",
                app.host.document.editor.status
            );
            let Shape::ConceptMass { spec } = &app.host.document.editor.project.elements[0].shape
            else {
                panic!()
            };
            let inserted = control_points(spec, 0.);
            assert_eq!(inserted.len(), 5);
            assert!(inserted[1][1].distance((points[0][1] + points[1][1]) * 0.5) < 1e-4);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, changed);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, raised);
            app.host.document.editor.redo();
            assert_eq!(app.host.document.editor.project, changed);
            let bytes =
                crate::model::ModelAdapter::export(&storage::JsonAdapter, &changed).unwrap();
            assert_eq!(
                crate::model::ModelAdapter::import(&storage::JsonAdapter, &bytes).unwrap(),
                changed
            );
            app.host.document.editor.set_selection(vec![id]);
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(edge)]);
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            // Escape on a new local session leaves the committed mass unchanged.
            let real_edge = app
                .wall_project_point(
                    r,
                    Point::new(
                        (points[0][1].x + points[1][1].x) * 0.5,
                        (points[0][1].y + points[1][1].y) * 0.5,
                    ),
                    9.25,
                )
                .unwrap();
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(real_edge)]);
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            let b = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_edge_vertical")))
                .unwrap();
            tap(&ctx, &mut app, true, b.center());
            frame(
                &ctx,
                &mut app,
                true,
                vec![key(Key::Escape, Modifiers::NONE)],
            );
            assert_eq!(app.host.document.editor.project, changed);
        }
    }
    #[test]
    fn mass_edge_invalid_text_outside_keeps_draft_escape_and_outside_valid_commits_once() {
        let (ctx, mut app, _) = fixture(UiLanguage::SimplifiedChinese);
        let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        let edge = app.wall_project_point(r, Point::new(4., 0.), 7.25).unwrap();
        let source = app.host.document.editor.project.clone();
        for text in ["abc", "1.5"] {
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![Event::PointerMoved(edge)]);
            }
            let b = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_edge_vertical")))
                .unwrap();
            tap(&ctx, &mut app, true, b.center());
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            let field = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("wall_pet_distance")))
                .unwrap();
            tap(&ctx, &mut app, true, field.center());
            frame(
                &ctx,
                &mut app,
                true,
                vec![key(Key::A, Modifiers::COMMAND), Event::Text(text.into())],
            );
            tap(&ctx, &mut app, true, pos2(780., 580.));
            if text == "abc" {
                assert!(app.wall_insert.is_some());
                assert_eq!(app.host.document.editor.project, source);
                assert!(app.host.document.editor.undo.is_empty());
                frame(&ctx, &mut app, true, vec![key(Key::Enter, Modifiers::NONE)]);
                assert!(app.wall_insert.is_some());
                frame(
                    &ctx,
                    &mut app,
                    true,
                    vec![key(Key::Escape, Modifiers::NONE)],
                );
                assert!(app.wall_insert.is_none());
                assert_eq!(app.host.document.editor.project, source);
            } else {
                assert!(
                    app.wall_insert.is_none(),
                    "{}",
                    app.host.document.editor.status
                );
                assert_eq!(app.host.document.editor.undo.len(), 1);
                let Shape::ConceptMass { spec } =
                    &app.host.document.editor.project.elements[0].shape
                else {
                    panic!()
                };
                assert_eq!(spec.envelope_height(), 7.5);
            }
        }
    }
    #[test]
    fn mass_edge_deformed_plan_actual_boundary_offset_matches_normal_push_and_insert() {
        use crate::concept_mass::{EdgeKind, MassEdge, MassFace, deformation as d};
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id) = fixture(language);
            app.view = View::Plan;
            app.host
                .document
                .editor
                .reshape(crate::reshape::ReshapeCommand::MassEdgeMove {
                    id,
                    edge: MassEdge {
                        index: 0,
                        kind: EdgeKind::Upper,
                    },
                    delta: glam::DVec3::new(0., -1., 2.),
                })
                .unwrap();
            app.host.document.editor.undo.clear();
            for _ in 0..3 {
                frame(&ctx, &mut app, false, vec![]);
            }
            let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            let output = frame(&ctx, &mut app, false, vec![]);
            let upper_node = app.screen(r, Point::new(0., -1.));
            assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(rect) if rect.fill==Color32::BLACK && rect.rect.center().distance(upper_node)<0.1 && rect.rect.width()==5.)),"actual moved upper node must be visible in plan");
            let point = Point::new(4., -1.);
            let at = app.screen(r, point);
            let hit = app
                .selected_polyline_hit(point, 8. / app.plan_scale)
                .unwrap();
            assert_eq!((hit.0, hit.1, hit.2), (id, None, Some(0)));
            tap(&ctx, &mut app, false, at);
            assert!(
                app.wall_insert.is_some(),
                "{}",
                app.host.document.editor.status
            );
            pet(&ctx, &mut app, false, C::OffsetEdge);
            let before = app.host.document.editor.project.clone();
            let field = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("wall_pet_distance")))
                .unwrap();
            tap(&ctx, &mut app, false, field.center());
            frame(
                &ctx,
                &mut app,
                false,
                vec![key(Key::A, Modifiers::COMMAND), Event::Text("0.25".into())],
            );
            let expected = crate::concept_mass::pushed_face(
                &before.elements[0],
                MassFace::Side(0),
                glam::DVec3::new(4., -1., 9.25),
                0.25,
            )
            .unwrap();
            frame(
                &ctx,
                &mut app,
                false,
                vec![key(Key::Enter, Modifiers::NONE)],
            );
            assert!(
                app.wall_insert.is_none(),
                "{}",
                app.host.document.editor.status
            );
            assert_eq!(app.host.document.editor.project.elements[0], expected);
            assert_eq!(app.host.document.editor.undo.len(), 1);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            tap(&ctx, &mut app, false, at);
            assert_eq!(app.wall_insert.as_ref().unwrap().command, C::InsertNode);
            frame(&ctx, &mut app, false, vec![Event::PointerMoved(at)]);
            frame(
                &ctx,
                &mut app,
                false,
                vec![key(Key::Enter, Modifiers::NONE)],
            );
            assert!(
                app.wall_insert.is_none(),
                "{}",
                app.host.document.editor.status
            );
            let Shape::ConceptMass { spec } = &app.host.document.editor.project.elements[0].shape
            else {
                panic!()
            };
            assert!(
                d::control_points(spec, 0.)[1][1].distance(glam::DVec3::new(4., -1., 9.25)) < 1e-6
            );
        }
    }
    #[test]
    fn mass_edge_stationary_jitter_and_zero_confirmation_are_noops_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for command in [C::MassEdgeHorizontal, C::MassEdgeVertical] {
                let (ctx, mut app, _) = fixture(language);
                let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
                let at = app.wall_project_point(r, Point::new(4., 0.), 7.25).unwrap();
                let original = app.host.document.editor.project.clone();
                for _ in 0..3 {
                    frame(&ctx, &mut app, true, vec![Event::PointerMoved(at)]);
                }
                let button_key = if command == C::MassEdgeVertical {
                    "mass_edge_vertical"
                } else {
                    "mass_edge_horizontal"
                };
                let button = ctx
                    .data(|d| d.get_temp::<Rect>(Id::new(button_key)))
                    .unwrap();
                tap(&ctx, &mut app, true, button.center());
                assert_eq!(app.host.document.editor.status, command.label());
                frame(
                    &ctx,
                    &mut app,
                    true,
                    vec![Event::PointerMoved(at + vec2(1., 1.))],
                );
                assert!(app.mass_edge_preview().is_none());
                frame(&ctx, &mut app, true, vec![key(Key::Enter, Modifiers::NONE)]);
                assert!(
                    app.wall_insert.is_none(),
                    "{}",
                    app.host.document.editor.status
                );
                assert_eq!(app.host.document.editor.project, original);
                assert!(app.host.document.editor.undo.is_empty());
            }
        }
    }
    fn hover_mass(ctx: &Context, app: &mut AtelierApp) {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        let e = &app.host.document.editor.project.elements[0];
        let Shape::ConceptMass { spec } = &e.shape else {
            panic!()
        };
        let p = app
            .wall_project_point(r, Point::new(4., 3.), spec.height + spec.bottom_offset)
            .unwrap();
        frame(ctx, app, true, vec![Event::PointerMoved(p)]);
        for _ in 0..3 {
            frame(ctx, app, true, vec![]);
        }
    }
    fn value(ctx: &Context, app: &mut AtelierApp, label: &str, text: &str) {
        if app.mass_parameters.is_none() {
            hover_mass(ctx, app);
        }
        for _ in 0..3 {
            frame(ctx, app, true, vec![]);
        }
        let r = ctx
            .data(|d| d.get_temp::<Rect>(Id::new(("mass_model_value", label))))
            .unwrap();
        tap(ctx, app, true, r.center());
        frame(
            ctx,
            app,
            true,
            vec![
                key(Key::A, Modifiers::COMMAND),
                if text.is_empty() {
                    key(Key::Backspace, Modifiers::NONE)
                } else {
                    Event::Text(text.into())
                },
            ],
        );
        frame(ctx, app, true, vec![]);
    }
    #[test]
    fn mass_edit_3d_height_offset_enter_escape_invalid_locked_and_undo_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id) = fixture(language);
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            let before = app.host.document.editor.project.clone();
            let camera = app.camera.matrix(4. / 3.);
            value(&ctx, &mut app, "Height", "9.25");
            assert_eq!(app.host.document.editor.project, before);
            frame(&ctx, &mut app, true, vec![push_key(Key::Escape)]);
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(app.camera.matrix(4. / 3.), camera);
            assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
            value(&ctx, &mut app, "Height", "-1");
            frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.host.document.editor.undo.is_empty());
            assert!(app.mass_parameters_preview().is_none());

            value(&ctx, &mut app, "Height", "9.25");
            value(&ctx, &mut app, "Bottom offset", "2.5");
            frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
            let after = app.host.document.editor.project.clone();
            let Shape::ConceptMass { spec } = &after.elements[0].shape else {
                panic!()
            };
            assert_eq!(spec.height, 9.25);
            assert_eq!(spec.bottom_offset, 2.5);
            assert_eq!(app.host.document.editor.undo.len(), 1);
            assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.host.document.editor.redo();
            assert_eq!(app.host.document.editor.project, after);
            app.host.document.editor.set_selection(vec![id]);
            app.host
                .document
                .editor
                .project
                .edit_state
                .locked
                .insert(id);
            let locked = app.host.document.editor.project.clone();
            hover_mass(&ctx, &mut app);
            assert!(app.mass_parameters.is_none());
            assert_eq!(app.host.document.editor.project, locked);
        }
    }
    #[test]
    fn mass_edit_option_canvas_pickup_then_create_and_model_node_drag_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id) = fixture(language);
            let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            frame(&ctx, &mut app, false, vec![]);
            let source = app.screen(r, Point::new(4., 3.));
            let before = app.host.document.editor.project.clone();
            modifier_click(&ctx, &mut app, source, Modifiers::ALT);
            assert_eq!(app.host.document.editor.tool, Tool::ConceptMass);
            assert_eq!(app.host.document.editor.concept_mass_height, 6.);
            assert_eq!(app.host.document.editor.concept_mass_bottom_offset, 1.25);
            assert_eq!(app.host.document.editor.project, before);
            frame(
                &ctx,
                &mut app,
                false,
                vec![Event::ModifiersChanged(Modifiers::NONE)],
            );
            for q in [Point::new(10., 0.), Point::new(12., 3.)] {
                let at = app.screen(r, q);
                tap(&ctx, &mut app, false, at);
            }
            assert_eq!(app.host.document.editor.project.elements.len(), 2);
            let Shape::ConceptMass { spec } = &app.host.document.editor.project.elements[1].shape
            else {
                panic!()
            };
            assert_eq!(spec.height, 6.);
            assert_eq!(spec.bottom_offset, 1.25);
            app.host.document.editor.set_tool(Tool::Select);
            app.host.document.editor.set_selection(vec![id]);
            let before = app.host.document.editor.project.clone();
            let h = app.host.document.editor.undo.len();
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            let a = app.wall_project_point(r, Point::new(0., 0.), 7.25).unwrap();
            let b = app
                .wall_project_point(r, Point::new(-1., -1.), 7.25)
                .unwrap();
            frame(
                &ctx,
                &mut app,
                true,
                vec![
                    Event::PointerMoved(a),
                    Event::PointerButton {
                        pos: a,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(b)]);
            assert!(app.wall_insert.is_some());
            assert_eq!(app.host.document.editor.project, before);
            frame(
                &ctx,
                &mut app,
                true,
                vec![Event::PointerButton {
                    pos: b,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            let after = app.host.document.editor.project.clone();
            assert_eq!(app.host.document.editor.undo.len(), h + 1);
            let Shape::ConceptMass { spec } = &after.elements[0].shape else {
                panic!()
            };
            assert!(spec.outline[0].distance(Point::new(-1., -1.)) < 1e-5);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.host.document.editor.redo();
            assert_eq!(app.host.document.editor.project, after);
        }
    }
    fn split_panes(app: &AtelierApp) -> [Rect; 2] {
        let r = app.workbench.panel_rects["view.canvas"];
        if app.view != View::Split {
            return [r, r];
        }
        let x = r.left() + r.width() * app.split as f32;
        [
            Rect::from_min_max(r.min, pos2(x - 3., r.bottom())),
            Rect::from_min_max(pos2(x + 3., r.top()), r.max),
        ]
    }
    #[test]
    fn mass_pet_viewport_owner_mouse_keyboard_numeric_cancel_history_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for model in [false, true] {
                for split in [false, true] {
                    for keyboard in [false, true] {
                        let (ctx, mut app, id) = fixture(language);
                        app.view = if split {
                            View::Split
                        } else if model {
                            View::Model
                        } else {
                            View::Plan
                        };
                        // Exercise both the manual and collaborative workspaces.
                        app.ai_workspace.enabled = keyboard;
                        for _ in 0..4 {
                            layers_frame_output(&ctx, &mut app, vec![]);
                        }
                        let panes = split_panes(&app);
                        let r = panes[usize::from(model)];
                        let project = |a: &AtelierApp, p: Point| {
                            if model {
                                a.wall_project_point(r, p, 7.25).unwrap()
                            } else {
                                a.screen(r, p)
                            }
                        };
                        let edge = project(&app, Point::new(4., 0.));
                        let before = app.host.document.editor.project.clone();
                        layers_click(&ctx, &mut app, edge);
                        assert!(
                            app.wall_insert.is_some(),
                            "split {model} edge={edge:?}: {}",
                            app.host.document.editor.status
                        );
                        for _ in 0..3 {
                            layers_frame_output(&ctx, &mut app, vec![]);
                        }
                        let button = ctx
                            .data(|d| d.get_temp::<Rect>(Id::new(("wall_pet", C::Curve as u8))))
                            .unwrap();
                        layers_click(&ctx, &mut app, button.center());
                        assert_eq!(
                            app.wall_insert.as_ref().unwrap().command,
                            C::Curve,
                            "split {model}: shared icon must activate"
                        );
                        let target = project(&app, Point::new(4., -2.));
                        layers_frame_output(&ctx, &mut app, vec![Event::PointerMoved(target)]);
                        assert_eq!(app.host.document.editor.project, before);
                        // Neither drawing nor hovering the other pane may interpret this session.
                        if split {
                            let other = panes[usize::from(!model)].center();
                            layers_click(&ctx, &mut app, other);
                            assert!(app.wall_insert.is_some());
                            assert_eq!(app.host.document.editor.project, before);
                        }
                        layers_frame_output(&ctx, &mut app, vec![Event::PointerMoved(target)]);
                        if keyboard {
                            layers_frame_output(
                                &ctx,
                                &mut app,
                                vec![key(Key::Enter, Modifiers::NONE)],
                            );
                        } else {
                            layers_click(&ctx, &mut app, target);
                        }
                        assert!(
                            app.wall_insert.is_none(),
                            "split {model}: {}",
                            app.host.document.editor.status
                        );
                        assert_eq!(app.host.document.editor.undo.len(), 1);
                        let after = app.host.document.editor.project.clone();
                        let Shape::ConceptMass { spec } = &after.elements[0].shape else {
                            panic!()
                        };
                        assert!(spec.arcs[0].is_some());
                        assert!(
                            (spec.arcs[0].unwrap().radius - 5.).abs() < 1e-3,
                            "split {model}: {:?}",
                            spec.arcs
                        );
                        app.host.document.editor.undo();
                        assert_eq!(app.host.document.editor.project, before);
                        app.host.document.editor.redo();
                        assert_eq!(app.host.document.editor.project, after);
                        app.host.document.editor.set_selection(vec![id]);
                        // The same numeric tracker belongs to the initiating pane only.
                        for _ in 0..3 {
                            layers_frame_output(&ctx, &mut app, vec![]);
                        }
                        let edge = project(&app, Point::new(8., 3.));
                        layers_click(&ctx, &mut app, edge);
                        for _ in 0..3 {
                            layers_frame_output(&ctx, &mut app, vec![]);
                        }
                        let button = ctx
                            .data(|d| {
                                d.get_temp::<Rect>(Id::new(("wall_pet", C::OffsetEdge as u8)))
                            })
                            .unwrap();
                        layers_click(&ctx, &mut app, button.center());
                        let field = ctx
                            .data(|d| d.get_temp::<Rect>(Id::new("wall_pet_distance")))
                            .unwrap();
                        layers_click(&ctx, &mut app, field.center());
                        layers_frame_output(
                            &ctx,
                            &mut app,
                            vec![key(Key::A, Modifiers::COMMAND), Event::Text("1.25".into())],
                        );
                        layers_frame_output(
                            &ctx,
                            &mut app,
                            vec![key(
                                if keyboard { Key::Enter } else { Key::Escape },
                                Modifiers::NONE,
                            )],
                        );
                        if keyboard {
                            // 1.25 m extends this edge beyond the adjoining arc's
                            // valid intersection. Rejection must preserve the session
                            // and document, then allow correction without restarting.
                            assert!(app.wall_insert.is_some());
                            assert_eq!(app.host.document.editor.project, after);
                            let field = ctx
                                .data(|d| d.get_temp::<Rect>(Id::new("wall_pet_distance")))
                                .unwrap();
                            layers_click(&ctx, &mut app, field.center());
                            layers_frame_output(
                                &ctx,
                                &mut app,
                                vec![key(Key::A, Modifiers::COMMAND), Event::Text("0.25".into())],
                            );
                            layers_frame_output(
                                &ctx,
                                &mut app,
                                vec![key(Key::Enter, Modifiers::NONE)],
                            );
                        }
                        assert!(
                            app.wall_insert.is_none(),
                            "model={model} split={split} keyboard={keyboard}: {}",
                            app.host.document.editor.status
                        );
                        if keyboard {
                            let numeric = app.host.document.editor.project.clone();
                            assert_ne!(numeric, after);
                            assert_eq!(app.host.document.editor.undo.len(), 2);
                            app.host.document.editor.undo();
                            assert_eq!(app.host.document.editor.project, after);
                            app.host.document.editor.redo();
                            assert_eq!(app.host.document.editor.project, numeric);
                        } else {
                            assert_eq!(app.host.document.editor.project, after);
                        }
                    }
                }
            }
        }
    }

    fn push_setup(language: UiLanguage) -> (Context, AtelierApp, u64, Rect, Pos2) {
        let (ctx, mut app, id) = fixture(language);
        app.view = View::Model;
        app.host
            .document
            .editor
            .project
            .plan_options
            .dimension_style = crate::view_settings::DimensionStyle::PlainMeter;
        for _ in 0..3 {
            frame(&ctx, &mut app, true, vec![]);
        }
        let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        let top = app.wall_project_point(r, Point::new(4., 3.), 7.25).unwrap();
        frame(&ctx, &mut app, true, vec![Event::PointerMoved(top)]);
        assert!(!app.mass_push_pull.enabled);
        (ctx, app, id, r, top)
    }
    #[test]
    fn complex_mass_hover_fragments_stay_inside_geometry_after_tessellation() {
        // A narrow cap fragment, typical of notches in a complex mass. Its
        // feathered acute corner must not expand to cover the model canvas.
        for ppp in [1., 2.] {
            let (ctx, mut app, id) = fixture(UiLanguage::English);
            ctx.set_pixels_per_point(ppp);
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            let points = vec![
                Point::new(220., 180.),
                Point::new(390., 180.0001),
                Point::new(230., 180.01),
            ];
            let bounds = Rect::from_points(
                &points
                    .iter()
                    .map(|p| pos2(p.x as f32, p.y as f32))
                    .collect::<Vec<_>>(),
            )
            .expand(1.);
            let before = app.host.document.editor.project.clone();
            let revision = app.host.document.editor.revision;
            let mut output = None;
            for _ in 0..3 {
                let mut out = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(rect),
                        events: vec![Event::PointerMoved(pos2(240., 180.2))],
                        ..Default::default()
                    },
                    |ui| {
                        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                            let response = ui.allocate_rect(rect, Sense::click_and_drag());
                            let owner = Id::new("complex_mass_hover_regression");
                            app.canvas_candidate_input(
                                ui,
                                rect,
                                &response,
                                owner,
                                vec![id],
                                &[id],
                                true,
                            );
                            app.paint_canvas_candidate(
                                ui,
                                rect,
                                owner,
                                &[crate::screen_selection::SelectionPath {
                                    id,
                                    points: points.clone(),
                                }],
                            );
                        });
                    },
                );
                out.textures_delta.clear();
                output = Some(out);
            }
            let out = output.unwrap();
            let color = Color32::from_rgb(40, 135, 210).gamma_multiply(0.13);
            let mut checked = 0;
            for primitive in ctx.tessellate(out.shapes, out.pixels_per_point) {
                if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                    for v in mesh.vertices.iter().filter(|v| v.color == color) {
                        checked += 1;
                        assert!(
                            v.pos.is_finite() && bounds.contains(v.pos),
                            "ppp={ppp}: {v:?} outside {bounds:?}"
                        );
                    }
                }
            }
            assert!(checked >= 3);
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(app.host.document.editor.revision, revision);
        }
    }
    #[test]
    fn mass_hover_clears_when_shift_takes_pointer_ownership() {
        let (ctx, mut app, _, _, top) = push_setup(UiLanguage::English);
        assert_eq!(
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(top)])
                .platform_output
                .cursor_icon,
            CursorIcon::None
        );
        let before = app.host.document.editor.project.clone();
        let out = frame(
            &ctx,
            &mut app,
            true,
            vec![Event::ModifiersChanged(Modifiers::SHIFT)],
        );
        assert_ne!(out.platform_output.cursor_icon, CursorIcon::None);
        assert_eq!(app.host.document.editor.project, before);
    }
    #[test]
    fn mass_push_pull_ui_click_move_numeric_cancel_invalid_cursor_and_history_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, _, r, top) = push_setup(language);
            let before = app.host.document.editor.project.clone();
            let out = frame(&ctx, &mut app, true, vec![Event::PointerMoved(top)]);
            assert_eq!(out.platform_output.cursor_icon, CursorIcon::None);
            tap(&ctx, &mut app, true, top);
            assert!(app.mass_push_pull_active());
            let delta = app.wall_project_point(r, Point::new(4., 3.), 8.25).unwrap() - top;
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(top + delta)]);
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.mass_push_pull_preview().is_some());
            frame(&ctx, &mut app, true, vec![Event::Text("-100".into())]);
            frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
            assert!(app.mass_push_pull_active());
            assert_eq!(app.host.document.editor.project, before);
            frame(&ctx, &mut app, true, vec![push_key(Key::Escape)]);
            assert!(!app.mass_push_pull_active());
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.host.document.editor.undo.is_empty());
            app.mass_push_pull.enabled = true;
            tap(&ctx, &mut app, true, top);
            frame(
                &ctx,
                &mut app,
                true,
                vec![Event::Text("1.25".into()), push_key(Key::Enter)],
            );
            assert!(!app.mass_push_pull_active());
            assert_eq!(app.host.document.editor.undo.len(), 1);
            let Shape::ConceptMass { spec } = &app.host.document.editor.project.elements[0].shape
            else {
                panic!()
            };
            assert_eq!(spec.height, 7.25);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.host.document.editor.redo();
            let out = frame(
                &ctx,
                &mut app,
                true,
                vec![Event::PointerMoved(pos2(20., 550.))],
            );
            assert_ne!(out.platform_output.cursor_icon, CursorIcon::None);
        }
    }
    #[test]
    fn mass_push_pull_ui_drag_side_release_and_conflict_protection() {
        let (ctx, mut app, _, r, _) = push_setup(UiLanguage::English);
        let at = app.wall_project_point(r, Point::new(4., 0.), 4.).unwrap();
        let end = app.wall_project_point(r, Point::new(4., -1.), 4.).unwrap();
        let before = app.host.document.editor.project.clone();
        frame(
            &ctx,
            &mut app,
            true,
            vec![
                Event::PointerMoved(at),
                Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        frame(&ctx, &mut app, true, vec![Event::PointerMoved(end)]);
        assert!(app.mass_push_pull_active());
        assert_eq!(app.host.document.editor.project, before);
        frame(
            &ctx,
            &mut app,
            true,
            vec![Event::PointerButton {
                pos: end,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.mass_push_pull_active());
        assert_eq!(app.host.document.editor.undo.len(), 1);
        let Shape::ConceptMass { spec } = &app.host.document.editor.project.elements[0].shape
        else {
            panic!()
        };
        assert!((spec.area() - 56.).abs() < 0.2, "area {}", spec.area());
        app.host.document.editor.undo();
        tap(&ctx, &mut app, true, at);
        assert!(app.mass_push_pull_active());
        app.path = "different-project".into();
        frame(&ctx, &mut app, true, vec![]);
        assert!(!app.mass_push_pull_active());
        assert_eq!(app.host.document.editor.project, before);
    }
    fn push_key(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn mass_push_pull_split_full_workspace_mouse_confirm_and_save_guard() {
        for ai in [false, true] {
            let (ctx, mut app, _) = fixture(UiLanguage::SimplifiedChinese);
            app.view = View::Split;
            app.ai_workspace.enabled = ai;
            for _ in 0..4 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            let r = split_panes(&app)[1];
            let top = app.wall_project_point(r, Point::new(4., 3.), 7.25).unwrap();
            let end = app.wall_project_point(r, Point::new(4., 3.), 8.25).unwrap();
            let before = app.host.document.editor.project.clone();
            layers_click(&ctx, &mut app, top);
            assert!(app.mass_push_pull_active());
            assert!(
                app.save_project_to(
                    &std::env::temp_dir()
                        .join("oa-must-not-save-draft.json")
                        .display()
                        .to_string()
                )
                .is_err()
            );
            layers_frame_output(&ctx, &mut app, vec![Event::PointerMoved(end)]);
            assert_eq!(app.host.document.editor.project, before);
            layers_click(&ctx, &mut app, end);
            assert!(!app.mass_push_pull_active());
            assert_eq!(app.host.document.editor.undo.len(), 1);
            let Shape::ConceptMass { spec } = &app.host.document.editor.project.elements[0].shape
            else {
                panic!()
            };
            assert!((spec.height - 7.).abs() < 1e-4);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
        }
    }

    #[test]
    fn mass_push_pull_tracker_hover_preserves_mouse_preview_then_enter() {
        let (ctx, mut app, _, r, top) = push_setup(UiLanguage::English);
        tap(&ctx, &mut app, true, top);
        // An Area's first sizing pass is invisible and non-interactive.
        for _ in 0..3 {
            frame(&ctx, &mut app, true, vec![]);
        }
        let end = app.wall_project_point(r, Point::new(4., 3.), 8.25).unwrap();
        frame(&ctx, &mut app, true, vec![Event::PointerMoved(end)]);
        let preview = app.mass_push_pull_preview().unwrap();
        let panel = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("mass_push_pull_tracker_rect")))
            .unwrap();
        frame(
            &ctx,
            &mut app,
            true,
            vec![Event::PointerMoved(panel.center())],
        );
        assert_eq!(app.mass_push_pull_preview().unwrap(), preview);
        frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
        assert!(!app.mass_push_pull_active());
        assert_eq!(app.host.document.editor.project, preview);
        assert_eq!(app.host.document.editor.undo.len(), 1);
    }

    #[test]
    fn mass_push_pull_outside_toolbar_click_confirms_once_without_click_through_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id) = fixture(language);
            app.view = View::Split;
            app.ai_workspace.enabled = true;
            for _ in 0..4 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            let r = split_panes(&app)[1];
            let top = app.wall_project_point(r, Point::new(4., 3.), 7.25).unwrap();
            let before = app.host.document.editor.project.clone();
            layers_click(&ctx, &mut app, top);
            assert!(app.mass_push_pull_active());
            let out = layers_frame_output(&ctx, &mut app, vec![Event::Text("2.5".into())]);
            assert!(text_center(&out.shapes, language.translate("Apply changes")).is_none());
            assert!(text_center(&out.shapes, language.translate("Cancel")).is_none());
            let outside = text_center(&out.shapes, language.translate("Find command…")).unwrap();
            assert!(
                !ctx.data(|d| d.get_temp::<Rect>(Id::new("mass_push_pull_tracker_rect")))
                    .unwrap()
                    .contains(outside)
            );
            layers_click(&ctx, &mut app, outside);
            assert!(!app.mass_push_pull_active());
            assert!(
                !app.workbench.search_open,
                "outside confirmation must not open command finder"
            );
            assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
            assert_eq!(app.host.document.editor.undo.len(), 1);
            let after = app.host.document.editor.project.clone();
            let Shape::ConceptMass { spec } = &after.elements[0].shape else {
                panic!()
            };
            assert_eq!(spec.height, 8.5);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.host.document.editor.redo();
            assert_eq!(app.host.document.editor.project, after);
            // The next deliberate click is no longer swallowed.
            layers_click(&ctx, &mut app, outside);
            assert!(app.workbench.search_open);
        }
    }

    #[test]
    fn mass_push_pull_invalid_outside_and_enter_keep_draft_escape_cancels() {
        for text in ["-100", "abc"] {
            let (ctx, mut app, _, _, top) = push_setup(UiLanguage::English);
            let before = app.host.document.editor.project.clone();
            tap(&ctx, &mut app, true, top);
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            let field = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_push_pull_distance")))
                .unwrap();
            tap(&ctx, &mut app, true, field.center());
            frame(
                &ctx,
                &mut app,
                true,
                vec![key(Key::A, Modifiers::COMMAND), Event::Text(text.into())],
            );
            tap(&ctx, &mut app, true, pos2(10., 550.));
            assert!(app.mass_push_pull_active());
            assert!(app.mass_push_pull_preview().is_none());
            assert_eq!(app.host.document.editor.project, before);
            frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
            assert!(app.mass_push_pull_active());
            frame(&ctx, &mut app, true, vec![push_key(Key::Escape)]);
            assert!(!app.mass_push_pull_active());
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.host.document.editor.undo.is_empty());
        }
    }

    #[test]
    fn mass_height_panel_outside_toolbar_confirms_both_fields_once_without_click_through() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for ai in [false, true] {
                let (ctx, mut app, id) = fixture(language);
                app.view = View::Split;
                app.ai_workspace.enabled = ai;
                for _ in 0..4 {
                    layers_frame_output(&ctx, &mut app, vec![]);
                }
                let r = split_panes(&app)[1];
                let top = app.wall_project_point(r, Point::new(4., 3.), 7.25).unwrap();
                for _ in 0..3 {
                    layers_frame_output(&ctx, &mut app, vec![Event::PointerMoved(top)]);
                }
                let before = app.host.document.editor.project.clone();
                for (label, text) in [("Height", "9.25"), ("Bottom offset", "2.5")] {
                    let field = ctx
                        .data(|d| d.get_temp::<Rect>(Id::new(("mass_model_value", label))))
                        .unwrap();
                    layers_click(&ctx, &mut app, field.center());
                    layers_frame_output(
                        &ctx,
                        &mut app,
                        vec![key(Key::A, Modifiers::COMMAND), Event::Text(text.into())],
                    );
                    assert_eq!(app.host.document.editor.project, before);
                }
                let preview = app.mass_parameters_preview().unwrap();
                let out = layers_frame_output(&ctx, &mut app, vec![]);
                let outside =
                    text_center(&out.shapes, language.translate("Find command…")).unwrap();
                layers_click(&ctx, &mut app, outside);
                assert_eq!(
                    app.host.document.editor.project, preview,
                    "ai={ai} {language:?}"
                );
                assert!(!app.workbench.search_open);
                assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
                assert_eq!(app.host.document.editor.undo.len(), 1);
                app.host.document.editor.undo();
                assert_eq!(app.host.document.editor.project, before);
                app.host.document.editor.redo();
                assert_eq!(app.host.document.editor.project, preview);
                layers_click(&ctx, &mut app, outside);
                assert!(app.workbench.search_open);
            }
        }
    }

    #[test]
    fn mass_height_panel_invalid_text_never_commits_a_stale_valid_value() {
        for text in ["abc", "", "NaN", "inf", "-1"] {
            let (ctx, mut app, id) = fixture(UiLanguage::English);
            let before = app.host.document.editor.project.clone();
            value(&ctx, &mut app, "Height", "9.25");
            value(&ctx, &mut app, "Height", text);
            let out = frame(&ctx, &mut app, true, vec![]);
            assert!(
                app.mass_parameters_preview().is_none(),
                "invalid text {text:?} must not use the previous valid candidate"
            );
            assert!(text_center(&out.shapes, "Apply changes").is_none());
            assert!(text_center(&out.shapes, "Cancel").is_none());
            tap(&ctx, &mut app, true, pos2(10., 550.));
            frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.mass_parameters_preview().is_none());
            assert!(app.mass_parameter_draft_active());
            assert!(
                app.save_project_to(
                    &std::env::temp_dir()
                        .join("oa-invalid-height-must-not-save.json")
                        .display()
                        .to_string()
                )
                .is_err()
            );
            frame(&ctx, &mut app, true, vec![push_key(Key::Escape)]);
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
            assert!(app.host.document.editor.undo.is_empty());
            assert!(!app.mass_parameter_draft_active());
        }
    }
    #[test]
    fn mass_height_panel_unchanged_confirmation_preserves_other_pending_properties() {
        let (ctx, mut app, id) = fixture(UiLanguage::English);
        let before = app.host.document.editor.project.clone();
        let mut pending = before.elements[0].clone();
        pending.name = "Pending property input".into();
        app.draft = Some(pending.clone());
        app.draft_source = Some(before.elements[0].clone());
        app.draft_id = Some(id);
        hover_mass(&ctx, &mut app);
        let field = ctx
            .data(|d| d.get_temp::<Rect>(Id::new(("mass_model_value", "Height"))))
            .unwrap();
        tap(&ctx, &mut app, true, field.center());
        tap(&ctx, &mut app, true, pos2(10., 550.));
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.host.document.editor.undo.is_empty());
        assert_eq!(app.draft_id, Some(id));
        assert_eq!(app.draft.as_ref(), Some(&pending));
    }

    #[test]
    fn mass_push_pull_large_coordinates_stationary_side_is_valid_noop() {
        let (ctx, mut app, _, r, _) = push_setup(UiLanguage::English);
        let delta = Point::new(54600., 50400.);
        if let Shape::ConceptMass { spec } = &mut app.host.document.editor.project.elements[0].shape
        {
            spec.transform(|p| Point::new(p.x + delta.x, p.y + delta.y));
        }
        app.camera.target += glam::DVec3::new(delta.x, delta.y, 0.);
        let before = app.host.document.editor.project.clone();
        let side = app
            .wall_project_point(r, Point::new(delta.x + 4., delta.y), 4.)
            .unwrap();
        tap(&ctx, &mut app, true, side);
        frame(&ctx, &mut app, true, vec![]);
        assert_eq!(app.mass_push_pull_preview().unwrap(), before);
        tap(&ctx, &mut app, true, side);
        assert!(!app.mass_push_pull_active());
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.host.document.editor.undo.is_empty());
    }

    #[test]
    fn mass_hover_popup_reaches_height_input_previews_and_leaves_without_activation() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, _) = fixture(language);
            app.view = View::Model;
            let before = app.host.document.editor.project.clone();
            frame(&ctx, &mut app, true, vec![]);
            assert!(app.mass_parameters.is_none());
            hover_mass(&ctx, &mut app);
            let panel = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_model_popup")))
                .unwrap();
            let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            let top = app.wall_project_point(r, Point::new(4., 3.), 7.25).unwrap();
            assert!(panel.min.distance(top) < 100.);
            assert!(!app.mass_push_pull_active());
            assert!(app.host.document.editor.undo.is_empty());
            frame(
                &ctx,
                &mut app,
                true,
                vec![Event::PointerMoved(panel.center())],
            );
            assert!(app.mass_parameters.is_some());
            value(&ctx, &mut app, "Height", "9.25");
            let preview = app.mass_parameters_preview().unwrap();
            let Shape::ConceptMass { spec } = &preview.elements[0].shape else {
                panic!()
            };
            assert_eq!(spec.height, 9.25);
            assert_eq!(app.host.document.editor.project, before);
            frame(&ctx, &mut app, true, vec![push_key(Key::Escape)]);
            assert!(app.mass_parameters_preview().is_none());
            frame(
                &ctx,
                &mut app,
                true,
                vec![Event::PointerMoved(pos2(15., 550.))],
            );
            frame(&ctx, &mut app, true, vec![]);
            assert!(app.mass_parameters.is_none());
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.host.document.editor.undo.is_empty());
        }
    }
    #[test]
    fn mass_hover_direct_face_distance_text_focus_and_local_confirmation_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, _, _, top) = push_setup(language);
            tap(&ctx, &mut app, true, top);
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            assert!(app.mass_push_pull_active());
            let field = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_push_pull_distance")))
                .unwrap();
            assert!(field.center().distance(top) < 250.);
            tap(&ctx, &mut app, true, field.center());
            frame(
                &ctx,
                &mut app,
                true,
                vec![key(Key::A, Modifiers::COMMAND), Event::Text("2.5".into())],
            );
            frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
            assert!(!app.mass_push_pull_active());
            let Shape::ConceptMass { spec } = &app.host.document.editor.project.elements[0].shape
            else {
                panic!()
            };
            assert_eq!(spec.height, 8.5);
            assert_eq!(app.host.document.editor.undo.len(), 1);
        }
    }
    #[test]
    fn mass_surface_draw_and_copy_preview_cancel_confirm_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id, r, _) = push_setup(language);
            app.host.document.editor.set_selection(vec![id]);
            let before = app.host.document.editor.project.clone();
            let source = before.elements.iter().find(|e| e.id == id).unwrap().clone();
            app.start_mass_surface(source.clone(), None);
            let a = app.wall_project_point(r, Point::new(3., 1.), 7.25).unwrap();
            let b = app.wall_project_point(r, Point::new(3., 5.), 7.25).unwrap();
            tap(&ctx, &mut app, true, a);
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(b)]);
            assert!(app.mass_surface_preview().is_some());
            assert_eq!(app.host.document.editor.project, before);
            frame(&ctx, &mut app, true, vec![push_key(Key::Escape)]);
            assert!(!app.mass_surface_active());
            assert_eq!(app.host.document.editor.project, before);
            app.start_mass_surface(source.clone(), None);
            tap(&ctx, &mut app, true, a);
            tap(&ctx, &mut app, true, b);
            assert!(!app.mass_surface_active());
            assert_eq!(app.host.document.editor.undo.len(), 1);
            let cut = app.host.document.editor.project.clone();
            let g = crate::concept_mass::derive(&cut.elements[0], 0.).unwrap();
            assert_eq!(g.mass_faces.unwrap().len(), 7);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.start_mass_surface(
                source,
                Some(crate::concept_mass::MassEdge {
                    index: 0,
                    kind: crate::concept_mass::EdgeKind::Upper,
                }),
            );
            tap(&ctx, &mut app, true, a);
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(b)]);
            assert!(app.mass_surface_preview().is_some());
            frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
            assert!(!app.mass_surface_active());
            assert_eq!(app.host.document.editor.undo.len(), 1);
            app.host.document.editor.undo();
            app.start_mass_surface(
                before.elements[0].clone(),
                Some(crate::concept_mass::MassEdge {
                    index: 0,
                    kind: crate::concept_mass::EdgeKind::Upper,
                }),
            );
            tap(&ctx, &mut app, true, a);
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(b)]);
            let field = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_surface_offset_rect")))
                .unwrap();
            tap(&ctx, &mut app, true, field.center());
            frame(
                &ctx,
                &mut app,
                true,
                vec![key(Key::A, Modifiers::COMMAND), Event::Text("NaN".into())],
            );
            frame(&ctx, &mut app, true, vec![push_key(Key::Enter)]);
            assert!(app.mass_surface_active());
            assert!(app.mass_surface_preview().is_none());
            assert_eq!(app.host.document.editor.project, before);
            frame(
                &ctx,
                &mut app,
                true,
                vec![key(Key::A, Modifiers::COMMAND), Event::Text("2".into())],
            );
            tap(&ctx, &mut app, true, pos2(780., 580.));
            assert!(!app.mass_surface_active());
            assert_eq!(app.host.document.editor.undo.len(), 1);
            frame(&ctx, &mut app, true, vec![key(Key::Z, Modifiers::COMMAND)]);
            assert_eq!(
                app.host.document.editor.project, before,
                "confirm must release input focus so keyboard undo remains available"
            );
        }
    }
    #[test]
    fn mass_surface_draw_snaps_nodes_edges_threshold_zoom_and_visibility() {
        use glam::DVec3 as V;
        for ppp in [1., 2.] {
            for span in [18., 50.] {
                let (ctx, mut app, id, _r, _) = push_setup(UiLanguage::SimplifiedChinese);
                ctx.set_pixels_per_point(ppp);
                for _ in 0..3 {
                    frame(&ctx, &mut app, true, vec![]);
                }
                let r = ctx
                    .data(|d| d.get_temp::<Rect>(Id::new("mass_surface_canvas_rect")))
                    .unwrap();
                app.camera.span = span;
                app.host.document.editor.set_selection(vec![id]);
                let source = app.host.document.editor.project.elements[0].clone();
                let before = app.host.document.editor.project.clone();
                let revision = app.host.document.editor.revision;
                let node = app.wall_project_point(r, Point::new(0., 0.), 7.25).unwrap();
                let center = app.wall_project_point(r, Point::new(4., 3.), 7.25).unwrap();
                let edge = app.wall_project_point(r, Point::new(8., 3.), 7.25).unwrap();
                app.start_mass_surface(source, None);
                let near = node + (center - node).normalized() * 3.;
                frame(&ctx, &mut app, true, vec![Event::PointerMoved(near)]);
                let (point, is_node) = app.mass_surface_snap_state().unwrap_or_else(||panic!("node snap ppp={ppp} span={span} near={near:?} node={node:?} visible={} active={} status={}",app.mass_model_point_visible(r,V::new(0.,0.,7.25),id),app.mass_surface_active(),app.host.document.editor.status));
                assert!(is_node);
                assert_eq!(point, V::new(0., 0., 7.25));
                tap(&ctx, &mut app, true, near);
                assert_eq!(app.mass_surface_first_point(), Some(point));
                let near = edge + (center - edge).normalized() * 3.;
                frame(&ctx, &mut app, true, vec![Event::PointerMoved(near)]);
                let (point, is_node) = app.mass_surface_snap_state().expect("edge snap");
                assert!(!is_node);
                assert!((point.x - 8.).abs() < 1e-10);
                assert_eq!(point.z, 7.25);
                assert!(app.mass_surface_preview().is_some());
                frame(
                    &ctx,
                    &mut app,
                    true,
                    vec![Event::PointerMoved(
                        edge + (center - edge).normalized() * 14.,
                    )],
                );
                assert!(app.mass_surface_snap_state().is_none());
                assert_eq!(app.host.document.editor.project, before);
                assert_eq!(app.host.document.editor.revision, revision);
                tap(&ctx, &mut app, true, near);
                assert!(!app.mass_surface_active());
                assert_eq!(app.host.document.editor.undo.len(), 1);
            }
        }
        let (ctx, mut app, id, r, _) = push_setup(UiLanguage::English);
        let source = app.host.document.editor.project.elements[0].clone();
        let mut project = app.host.document.editor.project.clone();
        let Shape::ConceptMass { mut spec } = source.shape.clone() else {
            unreachable!()
        };
        spec.bottom_offset = 8.;
        spec.height = 1.;
        spec.outline = vec![
            Point::new(-10., -10.),
            Point::new(18., -10.),
            Point::new(18., 16.),
            Point::new(-10., 16.),
        ];
        project.add(0, Material::Concrete, Shape::ConceptMass { spec });
        app.host.document.editor = Editor::new(project);
        app.host.document.editor.set_tool(Tool::Select);
        app.host.document.editor.set_selection(vec![id]);
        app.start_mass_surface(source, None);
        let p = app.wall_project_point(r, Point::new(4., 0.), 7.25).unwrap();
        frame(&ctx, &mut app, true, vec![Event::PointerMoved(p)]);
        assert!(
            app.mass_surface_snap_state().is_none(),
            "occluded edge must not snap"
        );
    }
    #[test]
    fn mass_edge_merge_magnet_intent_entry_hold_release_and_real_confirm() {
        use crate::concept_mass::{EdgeKind, MassEdge};
        use glam::DVec3 as V;
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id, r, _) = push_setup(language);
            app.host.document.editor.set_selection(vec![id]);
            let source = app.host.document.editor.project.clone();
            let edge = MassEdge {
                index: 0,
                kind: EdgeKind::Upper,
            };
            let a = V::new(0., 0., 7.25);
            let b = V::new(8., 0., 7.25);
            let project = |app: &AtelierApp, p: V| {
                app.wall_project_point(r, Point::new(p.x, p.y), p.z)
                    .unwrap()
            };
            let delta_at = |pixels: f32| {
                let mut lo = 0.;
                let mut hi = 2.;
                for _ in 0..45 {
                    let m = (lo + hi) * 0.5;
                    let delta = V::Z * (-6. + m);
                    let score = project(&app, a + delta)
                        .distance(project(&app, a - V::Z * 6.))
                        .max(project(&app, b + delta).distance(project(&app, b - V::Z * 6.)));
                    if score < pixels { lo = m } else { hi = m }
                }
                V::Z * (-6. + (lo + hi) * 0.5)
            };
            let (snap, target) = app
                .mass_edge_merge_translation(r, id, edge, delta_at(6.), true, true, None)
                .unwrap();
            assert_eq!(snap, -V::Z * 6.);
            assert!(
                app.mass_edge_merge_translation(r, id, edge, delta_at(10.), true, true, None)
                    .is_none()
            );
            assert!(
                app.mass_edge_merge_translation(
                    r,
                    id,
                    edge,
                    delta_at(10.),
                    true,
                    true,
                    Some(target)
                )
                .is_some()
            );
            assert!(
                app.mass_edge_merge_translation(
                    r,
                    id,
                    edge,
                    delta_at(14.),
                    true,
                    true,
                    Some(target)
                )
                .is_none()
            );
            assert!(
                app.mass_edge_merge_translation(r, id, edge, V::Z * 6., true, true, None)
                    .is_none()
            );
            let top = project(&app, V::new(4., 0., 7.25));
            let bottom = project(&app, V::new(4., 0., 1.25));
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(top)]);
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            let button = ctx
                .data(|d| d.get_temp::<Rect>(Id::new("mass_edge_vertical")))
                .unwrap();
            tap(&ctx, &mut app, true, button.center());
            frame(&ctx, &mut app, true, vec![Event::PointerMoved(bottom)]);
            assert!(
                ctx.data(|d| d.get_temp::<Option<[V; 2]>>(Id::new("mass_edge_merge_snap")))
                    .flatten()
                    .is_some()
            );
            assert_eq!(app.host.document.editor.project, source);
            let preview = app.mass_edge_preview().unwrap();
            let Shape::ConceptMass { spec } = &preview.elements[0].shape else {
                unreachable!()
            };
            assert_eq!(spec.polyhedron.as_ref().unwrap().vertices.len(), 6);
            tap(&ctx, &mut app, true, bottom);
            assert!(app.wall_insert.is_none());
            assert_eq!(app.host.document.editor.undo.len(), 1);
            let g = crate::concept_mass::derive(&app.host.document.editor.project.elements[0], 0.)
                .unwrap();
            assert!((g.volume_m3 - 144.).abs() < 1e-6);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, source);
        }
    }

    #[test]
    fn mass_edit_3d_option_pickup_and_info_box_height_without_hover_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id) = fixture(language);
            let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            for _ in 0..3 {
                frame(&ctx, &mut app, true, vec![]);
            }
            // Selected in 3D without hovering the face: Info Box still exposes height & bottom offset.
            assert!(app.mass_parameters.is_none());
            app.sync_info_box_concept_mass();
            let state = app.info_box_concept_mass.as_mut().unwrap();
            assert_eq!(state.element_id, id);
            assert_eq!(state.height, 6.);
            assert_eq!(state.bottom_offset, 1.25);

            // Invalid height rejects without mutating project or undo history.
            let before = app.host.document.editor.project.clone();
            state.height = -2.;
            state.dirty = true;
            assert!(!app.commit_info_box_concept_mass());
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.host.document.editor.undo.is_empty());

            // Valid height and bottom offset commit as one undoable transaction.
            let state = app.info_box_concept_mass.as_mut().unwrap();
            state.height = 8.5;
            state.bottom_offset = 0.75;
            state.dirty = true;
            assert!(app.commit_info_box_concept_mass());
            let after = app.host.document.editor.project.clone();
            let Shape::ConceptMass { spec } = &after.elements[0].shape else {
                panic!()
            };
            assert_eq!(spec.height, 8.5);
            assert_eq!(spec.bottom_offset, 0.75);
            assert_eq!(app.host.document.editor.undo.len(), 1);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.host.document.editor.redo();
            assert_eq!(app.host.document.editor.project, after);

            // 3D Option+click picks up the updated parameters and arms ConceptMass creation.
            let target = app.wall_project_point(r, Point::new(4., 3.), 9.25).unwrap();
            frame(
                &ctx,
                &mut app,
                true,
                vec![
                    Event::ModifiersChanged(Modifiers::ALT),
                    Event::PointerMoved(target),
                ],
            );
            for pressed in [true, false] {
                frame(
                    &ctx,
                    &mut app,
                    true,
                    vec![
                        Event::ModifiersChanged(Modifiers::ALT),
                        Event::PointerMoved(target),
                        Event::PointerButton {
                            pos: target,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::ALT,
                        },
                    ],
                );
            }
            frame(
                &ctx,
                &mut app,
                true,
                vec![Event::ModifiersChanged(Modifiers::NONE)],
            );
            assert_eq!(app.host.document.editor.tool, Tool::ConceptMass);
            assert_eq!(app.host.document.editor.concept_mass_height, 8.5);
            assert_eq!(app.host.document.editor.concept_mass_bottom_offset, 0.75);
            assert_eq!(app.host.document.editor.project, after);
        }
    }

    #[test]
    fn large_mass_selection_split_exit_by_escape_and_empty_click_stays_fast_and_complete() {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut app = AtelierApp::from_renderer(None, "large-mass-exit".into());
        let mut project = Project::default();
        let n_masses = 120usize;
        let n_pts = 40usize;
        for i in 0..n_masses {
            let cx = (i % 12) as f64 * 12. + 5.;
            let cy = (i / 12) as f64 * 12. + 5.;
            let mut outline = Vec::with_capacity(n_pts);
            for k in 0..n_pts {
                let ang = (k as f64 / n_pts as f64) * std::f64::consts::TAU;
                let r = 4.0 + 0.4 * ((k * 3) as f64).sin();
                outline.push(Point::new(cx + r * ang.cos(), cy + r * ang.sin()));
            }
            let id = project.add(
                0,
                Material::Plaster,
                Shape::ConceptMass {
                    spec: crate::concept_mass::ConceptMassSpec {
                        outline,
                        arcs: vec![],
                        hole_arcs: vec![],
                        holes: vec![],
                        height: 4. + (i % 5) as f64,
                        bottom_offset: 0.,
                        deformation: vec![],
                        polyhedron: None,
                    },
                },
            );
            if let Some(e) = project.elements.iter_mut().find(|e| e.id == id) {
                e.name = format!("M{i}");
            }
        }
        if project.stories.is_empty() {
            project.stories.push(crate::model::Story {
                id: 0,
                name: "0".into(),
                elevation: 0.,
            });
        }
        let all_ids: Vec<u64> = project.elements.iter().map(|e| e.id).collect();
        app.host.document.editor = Editor::new(project);
        app.view = View::Split;
        app.activate_named_tool("Concept mass");
        let run_ws = |ctx: &Context, app: &mut AtelierApp, events: Vec<Event>| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 900.))),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    app.workspace(ui);
                },
            );
            output.textures_delta.clear();
        };
        run_ws(&ctx, &mut app, vec![]);
        // Place a marquee first, then activate Concept mass and Cmd+A to select all masses.
        app.place_marquee(crate::geometry::rectangle_polygon(
            Point::new(-5., -5.),
            Point::new(200., 200.),
        ));
        assert!(app.host.document.editor.marquee.is_some());
        app.activate_named_tool("Concept mass");
        run_ws(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::A,
                physical_key: Some(Key::A),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
        );
        assert_eq!(app.host.document.editor.tool, Tool::ConceptMass);
        assert_eq!(app.host.document.editor.selection_ids().len(), n_masses);

        // Verify Escape transitions: creation -> Select -> clear selection -> remove marquee.
        let esc = || {
            vec![Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]
        };
        run_ws(&ctx, &mut app, esc());
        assert_eq!(app.host.document.editor.tool, Tool::Select);
        assert_eq!(app.host.document.editor.selection_ids().len(), n_masses);
        assert!(app.host.document.editor.marquee.is_some());
        run_ws(&ctx, &mut app, esc());
        assert!(app.host.document.editor.selection_ids().is_empty());
        assert!(app.host.document.editor.marquee.is_some());
        run_ws(&ctx, &mut app, esc());
        assert!(app.host.document.editor.marquee.is_none());

        // Re-select all masses, move pointer into the 3D pane empty area and click to deselect.
        app.host.document.editor.set_selection(all_ids.clone());
        assert_eq!(app.host.document.editor.selection_ids().len(), n_masses);
        let empty_3d = pos2(680., 800.);
        let t0 = std::time::Instant::now();
        run_ws(&ctx, &mut app, vec![Event::PointerMoved(empty_3d)]);
        run_ws(
            &ctx,
            &mut app,
            vec![Event::PointerButton {
                pos: empty_3d,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        run_ws(
            &ctx,
            &mut app,
            vec![Event::PointerButton {
                pos: empty_3d,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let elapsed = t0.elapsed();
        assert!(
            app.host.document.editor.selection_ids().is_empty(),
            "clicking empty 3D canvas must clear large selection"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(3),
            "empty 3D hover+click deselect regressed to {elapsed:?}"
        );

        // Undo after a mass edit, re-select and exit cleanly via Escape.
        app.host.document.editor.set_selection(vec![all_ids[0]]);
        let count_before = app.host.document.editor.project.elements.len();
        app.host.document.editor.delete();
        assert_eq!(
            app.host.document.editor.project.elements.len(),
            count_before - 1
        );
        app.host.document.editor.undo();
        assert_eq!(
            app.host.document.editor.project.elements.len(),
            count_before
        );
        app.host.document.editor.set_selection(all_ids);
        run_ws(&ctx, &mut app, esc());
        assert!(app.host.document.editor.selection_ids().is_empty());
    }
}

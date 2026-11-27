mod compact_window {
    use super::*;

    fn frame(
        ctx: &Context,
        app: &mut AtelierApp,
        size: Vec2,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events: discrete_key_events(ctx, events),
            ..Default::default()
        };
        app.mass_panel_raw_input(&mut input);
        let mut out = ctx.run_ui(input, |ui| app.workspace(ui));
        out.textures_delta.clear();
        out
    }
    fn settle(ctx: &Context, app: &mut AtelierApp, size: Vec2) -> egui::FullOutput {
        for _ in 0..4 {
            frame(ctx, app, size, vec![]);
        }
        frame(ctx, app, size, vec![])
    }
    fn tap(ctx: &Context, app: &mut AtelierApp, size: Vec2, at: Pos2) {
        frame(ctx, app, size, vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                size,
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
    fn named(ctx: &Context, app: &mut AtelierApp, size: Vec2, label: &str) {
        let out = settle(ctx, app, size);
        let at = out
            .shapes
            .iter()
            .find_map(|s| {
                text_center(std::slice::from_ref(s), app.language.translate(label))
                    .filter(|p| s.clip_rect.contains(*p))
            })
            .unwrap_or_else(|| panic!("visible {label} at {size:?}"));
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains(at));
        tap(ctx, app, size, at);
    }

    #[test]
    fn compact_window_resize_preserves_model_history_draft_and_saved_layout_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for ai in [false, true] {
                let (ctx, mut app) = setup();
                app.in_window_menus = false;
                app.language = language;
                app.ai_workspace.enabled = ai;
                settle(&ctx, &mut app, vec2(1400., 900.));
                let layout = app.workbench.workspace.clone();
                let project = app.host.document.editor.project.clone();
                let revision = app.host.document.editor.revision;
                app.host.document.editor.set_tool(Tool::ConceptMass);
                app.host.document.editor.click(Point::new(0., 0.), 0.);
                let draft = app.host.document.editor.polyline_points.clone();
                for size in [
                    vec2(320., 240.),
                    vec2(320., 900.),
                    vec2(600., 700.),
                    vec2(1050., 300.),
                    vec2(1400., 900.),
                ] {
                    settle(&ctx, &mut app, size);
                    let r = app.workbench.panel_rects["view.canvas"];
                    assert!(r.width() > 80. && r.height() > 70., "{size:?} canvas={r:?}");
                    assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(r));
                    assert_eq!(app.workbench.workspace, layout);
                    assert_eq!(app.host.document.editor.project, project);
                    assert_eq!(app.host.document.editor.revision, revision);
                    assert_eq!(app.host.document.editor.polyline_points, draft);
                    assert!(app.host.document.editor.undo.is_empty());
                }
            }
        }
    }

    #[test]
    fn compact_window_continuous_resize_restores_floating_geometry_through_normal_widths() {
        let (ctx, mut app) = setup();
        app.in_window_menus = false;
        app.workbench.workspace.groups[1].placement =
            crate::workbench::workspace::Placement::Floating;
        app.workbench.workspace.groups[1].floating = crate::workbench::workspace::FloatRect {
            x: 1000,
            y: 300,
            width: 320,
            height: 460,
        };
        let saved = app.workbench.workspace.clone();
        for size in [
            vec2(1600., 1000.),
            vec2(1200., 900.),
            vec2(1000., 800.),
            vec2(800., 600.),
            vec2(600., 700.),
            vec2(320., 240.),
            vec2(800., 600.),
            vec2(1600., 1000.),
        ] {
            settle(&ctx, &mut app, size);
            assert_eq!(
                app.workbench.workspace, saved,
                "viewport {size:?} must not rewrite floating geometry"
            );
        }
        let r = app.workbench.panel_rects["workspace.navigator"];
        assert!(
            (r.min.x - 1000.).abs() < 2. && (r.min.y - 300.).abs() < 2.,
            "restored {r:?}"
        );
    }

    #[test]
    fn compact_window_minimum_popups_remain_in_bounds_and_do_not_close_on_parameter_click() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = setup();
            app.in_window_menus = false;
            app.language = language;
            app.host.document.editor.set_tool(Tool::ConceptMass);
            let size = vec2(320., 240.);
            named(&ctx, &mut app, size, "INFO BOX");
            let out = settle(&ctx, &mut app, size);
            let at = text_center(&out.shapes, language.translate("Height")).unwrap();
            assert!(Rect::from_min_size(Pos2::ZERO, size).contains(at));
            tap(&ctx, &mut app, size, at);
            assert!(egui::Popup::is_any_open(&ctx));
            assert!(!app.host.document.editor.drawing_input_started());
            frame(
                &ctx,
                &mut app,
                size,
                vec![key(Key::Escape, Modifiers::NONE)],
            );
            for view in [View::Plan, View::Model, View::Split] {
                app.view = view;
                settle(&ctx, &mut app, size);
                let canvas = app.workbench.panel_rects["view.canvas"];
                assert!(
                    canvas.width() >= 300. && canvas.height() > 140.,
                    "{view:?} {canvas:?}"
                );
                assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(canvas));
                for (index, r) in app
                    .navigation
                    .control_rects
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, r)| r.map(|r| (i, r)))
                {
                    let mut pane = canvas;
                    if view == View::Split {
                        let x = canvas.left() + canvas.width() * app.split as f32;
                        if index == 0 {
                            pane.max.x = x - 3.;
                        } else {
                            pane.min.x = x + 3.;
                        }
                    }
                    assert!(
                        pane.contains_rect(r),
                        "{view:?} navigation outside canvas {r:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn compact_window_manual_mouse_tool_parameters_create_cancel_history_and_reopen_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = setup();
            app.language = language;
            app.in_window_menus = false;
            app.view = View::Plan;
            app.host.document.editor.snap = false;
            let size = vec2(320., 700.);
            let before = app.host.document.editor.project.clone();
            named(&ctx, &mut app, size, "Toolbox");
            named(&ctx, &mut app, size, "Concept mass");
            assert_eq!(app.host.document.editor.tool, Tool::ConceptMass);
            assert!(!egui::Popup::is_any_open(&ctx));
            named(&ctx, &mut app, size, "INFO BOX");
            let out = settle(&ctx, &mut app, size);
            let label = text_center(&out.shapes, language.translate("Height")).unwrap();
            let at = out
                .shapes
                .iter()
                .filter_map(|s| {
                    if let egui::Shape::Text(t) = &s.shape {
                        let p = t.pos + t.galley.size() * 0.5;
                        if t.galley.text().ends_with(" m")
                            && (p.y - label.y).abs() < 12.
                            && p.x > label.x
                            && s.clip_rect.contains(p)
                        {
                            return Some(p);
                        }
                    }
                    None
                })
                .min_by(|a, b| a.x.total_cmp(&b.x))
                .expect("height numeric control is visible");
            tap(&ctx, &mut app, size, at);
            frame(
                &ctx,
                &mut app,
                size,
                vec![
                    key(Key::A, Modifiers::COMMAND),
                    Event::Text("8.25".into()),
                    key(Key::Enter, Modifiers::NONE),
                ],
            );
            assert_eq!(app.host.document.editor.concept_mass_height, 8.25);
            frame(
                &ctx,
                &mut app,
                size,
                vec![key(Key::Escape, Modifiers::NONE)],
            );
            assert_eq!(app.host.document.editor.project, before);
            // Menu dismissal must not exit the tool or consume the next canvas click.
            assert_eq!(app.host.document.editor.tool, Tool::ConceptMass);
            settle(&ctx, &mut app, size);
            let r = app.workbench.panel_rects["view.canvas"];
            tap(&ctx, &mut app, size, r.center() - vec2(50., 40.));
            tap(&ctx, &mut app, size, r.center() + vec2(50., 40.));
            assert_eq!(
                app.host.document.editor.project.elements.len(),
                1,
                "{}",
                app.host.document.editor.status
            );
            let saved = app.host.document.editor.project.clone();
            assert_eq!(app.host.document.editor.undo.len(), 1);
            frame(&ctx, &mut app, size, vec![key(Key::Z, Modifiers::COMMAND)]);
            assert_eq!(app.host.document.editor.project.elements.len(), 0);
            frame(
                &ctx,
                &mut app,
                size,
                vec![key(
                    Key::Z,
                    Modifiers {
                        shift: true,
                        ..Modifiers::COMMAND
                    },
                )],
            );
            assert_eq!(app.host.document.editor.project, saved);
            tap(&ctx, &mut app, size, r.center());
            frame(
                &ctx,
                &mut app,
                size,
                vec![key(Key::Escape, Modifiers::NONE)],
            );
            assert_eq!(app.host.document.editor.project, saved);
            let dir = std::env::temp_dir().join(format!(
                "openarchi-compact-{}",
                crate::storage::new_document_identity()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("compact.openarchi.json");
            crate::storage::save(&saved, &path).unwrap();
            assert_eq!(crate::storage::load(&path).unwrap(), saved);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

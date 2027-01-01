mod auxiliary_library_display {
    use super::*;

    fn fixture() -> (Context, AtelierApp) {
        let (ctx, mut app, id) = setup();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let Shape::GsmObject { spec } = &app
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .shape
        else {
            panic!("authored fixture")
        };
        let original = (**spec).clone();
        let entry = |name: &str, placeable: Option<bool>, error: Option<&str>| {
            let instance = placeable.map(|placeable| {
                let mut instance = original.clone();
                let mut definition = instance.bundle.definition().clone();
                definition.name = name.into();
                definition.placeable = placeable;
                instance.bundle = Arc::new(
                    gsm::instance::Bundle::new(
                        definition,
                        Default::default(),
                        instance.bundle.source().clone(),
                    )
                    .unwrap(),
                );
                instance
            });
            gsm::catalog::Entry {
                path: format!("/explicit/{name}.gsm").into(),
                name: name.into(),
                instance,
                error: error.map(str::to_owned),
                warnings: vec![],
                parameter_rules: Default::default(),
            }
        };
        let catalogue = Arc::new(Catalogue {
            source: "/explicit/authored.libpack".into(),
            entries: vec![
                entry("MacroNamedChair", Some(true), None),
                entry("PlainDependency", Some(false), Some("GSM_NOT_PLACEABLE")),
                entry("FailedBed", Some(true), Some("GDL_PARAMETER_ERROR")),
                entry("UnknownMacro", None, Some("INVALID_GSM_XML")),
            ],

            resident: Default::default(),
        });
        app.gsm_ui.catalogue = Some(catalogue.clone());
        *app.host.gsm_catalogue.lock().unwrap() = Some(catalogue);
        (ctx, app)
    }

    fn frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) -> FullOutput {
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| app.gsm_object_dialogs(ui.ctx()),
        );
        output.textures_delta.clear();
        output
    }

    fn text_location(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Option<Pos2> {
        fn find(shape: &egui::epaint::Shape, needle: &str) -> Option<Pos2> {
            match shape {
                egui::epaint::Shape::Text(text) if text.galley.job.text.contains(needle) => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().find_map(|shape| find(shape, needle))
                }
                _ => None,
            }
        }
        shapes.iter().find_map(|shape| find(&shape.shape, needle))
    }

    fn click(ctx: &Context, app: &mut AtelierApp, at: Pos2) {
        for pressed in [true, false] {
            frame(
                ctx,
                app,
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

    #[test]
    fn auxiliary_macros_default_hidden_and_toggle_never_arms_them_for_placement_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = fixture();
            app.language = language;
            app.gsm_activate_object_tool();
            app.gsm_open_object_settings();
            let before = app.host.document.editor.project.clone();
            let revision = app.host.context().revision;
            for _ in 0..3 {
                frame(&ctx, &mut app, vec![]);
            }
            let output = frame(&ctx, &mut app, vec![]);
            assert!(!app.gsm_ui.show_auxiliary);
            assert!(
                text_location(&output.shapes, "MacroNamedChair").is_some(),
                "placeable name containing Macro must remain visible"
            );
            assert!(text_location(&output.shapes, "FailedBed").is_some());
            assert!(
                text_location(&output.shapes, "UnknownMacro").is_some(),
                "unknown parse failure cannot be hidden by a name heuristic"
            );
            assert!(text_location(&output.shapes, "PlainDependency").is_none());
            let label = if language == UiLanguage::SimplifiedChinese {
                "显示辅助宏"
            } else {
                "Show auxiliary macros"
            };
            click(
                &ctx,
                &mut app,
                text_location(&output.shapes, label).unwrap(),
            );
            assert!(app.gsm_ui.show_auxiliary);
            let output = frame(&ctx, &mut app, vec![]);
            let auxiliary = text_location(&output.shapes, "PlainDependency").unwrap();
            assert!(
                text_location(
                    &output.shapes,
                    if language == UiLanguage::SimplifiedChinese {
                        "辅助依赖"
                    } else {
                        "Auxiliary dependency"
                    }
                )
                .is_some()
            );
            click(&ctx, &mut app, auxiliary);
            assert!(
                app.host.object_tool.draft.is_none(),
                "a displayed auxiliary dependency is not a selectable object"
            );
            assert!(app.host.object_tool.defaults.is_none());
            let output = frame(&ctx, &mut app, vec![]);
            click(
                &ctx,
                &mut app,
                text_location(&output.shapes, "UnknownMacro").unwrap(),
            );
            assert!(app.gsm_ui.error.contains("INVALID_GSM_XML"));
            assert!(app.host.object_tool.draft.is_none());
            let output = frame(&ctx, &mut app, vec![]);
            click(
                &ctx,
                &mut app,
                text_location(&output.shapes, "MacroNamedChair").unwrap(),
            );
            assert_eq!(
                app.host
                    .object_tool
                    .draft
                    .as_ref()
                    .unwrap()
                    .value
                    .instance
                    .bundle
                    .definition()
                    .name,
                "MacroNamedChair"
            );
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(app.host.context().revision, revision);
            assert!(app.host.document.editor.undo.is_empty());
        }
    }

    #[test]
    fn manager_counts_auxiliary_macros_separately_from_object_failures_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = fixture();
            app.language = language;
            app.host
                .document
                .editor
                .project
                .gsm_libraries
                .push(gsm::catalog::Registration {
                    path: "/explicit/authored.libpack".into(),
                    converter: "/explicit/unused".into(),
                    converter_sha256: "0".repeat(64),
                    dependency_roots: vec![],
                });
            let before = app.host.document.editor.project.clone();
            app.gsm_open_library_manager();
            for _ in 0..3 {
                frame(&ctx, &mut app, vec![]);
            }
            let output = frame(&ctx, &mut app, vec![]);
            let counts = if language == UiLanguage::SimplifiedChinese {
                "对象 2 · 对象求值失败 1 · 辅助宏 1 · 解析未确认 1"
            } else {
                "Objects 2 · Object evaluation failures 1 · Auxiliary macros 1 · Unclassified 1"
            };
            assert!(
                text_location(&output.shapes, counts).is_some(),
                "{language:?}: auxiliary GSM_NOT_PLACEABLE is not an object failure"
            );
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(app.host.context().revision, 0);
            assert!(app.host.document.editor.undo.is_empty());
        }
    }
}

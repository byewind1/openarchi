// Associative dimension binding panel tests; included by ui_tests.rs so the
// shared headless helpers are in scope.
mod annotation_bind {
    use super::*;

    fn fixture(language: UiLanguage) -> (Context, AtelierApp, u64, u64) {
        let (ctx, mut app) = setup();
        app.language = language;
        let mut project = Project::default();
        let wall = project.add(
            0,
            Material::Plaster,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(8., 0.),
                height: 3.,
                thickness: 0.2,
            },
        );
        let dimension = project.add(
            0,
            Material::Plaster,
            Shape::Drafting {
                spec: crate::drafting::DraftingSpec {
                    geometry: crate::drafting::DraftingGeometry::Annotation {
                        spec: crate::annotation::AnnotationSpec {
                            mode: crate::annotation::AnnotationMode::Static,
                            geometry: crate::annotation::AnnotationGeometry::Linear {
                                start: Point::new(0., 0.),
                                end: Point::new(8., 0.),
                                axis_degrees: 0.,
                                offset_m: 1.,
                                source: None,
                            },
                            ..Default::default()
                        },
                    },
                    style: Default::default(),
                    source_identity: None,
                },
            },
        );
        app.host.document.editor = Editor::new(project);
        (ctx, app, wall, dimension)
    }

    fn click(ctx: &Context, app: &mut AtelierApp, id: Id) -> bool {
        let Some(rect) = ctx.data(|d| d.get_temp::<Rect>(id)) else {
            return false;
        };
        layers_frame_output(ctx, app, vec![Event::PointerMoved(rect.center())]);
        layers_frame_output(
            ctx,
            app,
            vec![
                Event::PointerMoved(rect.center()),
                Event::PointerButton {
                    pos: rect.center(),
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        layers_frame_output(
            ctx,
            app,
            vec![Event::PointerButton {
                pos: rect.center(),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        true
    }

    fn spec_of(app: &AtelierApp) -> crate::annotation::AnnotationSpec {
        let element = app
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| matches!(e.shape, Shape::Drafting { .. }))
            .unwrap()
            .clone();
        let Shape::Drafting { spec } = &element.shape else {
            panic!()
        };
        let crate::drafting::DraftingGeometry::Annotation { spec } = &spec.geometry else {
            panic!()
        };
        spec.clone()
    }

    #[test]
    fn annotation_panel_binds_and_detaches_one_wall_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, wall, dimension) = fixture(language);
            let before = app.host.document.editor.project.clone();
            // The dialog edits a draft clone; opening mirrors the app's own
            // double-click entry that stores the element into element_settings.
            let draft = app
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == dimension)
                .unwrap()
                .clone();
            app.element_settings = Some(draft);
            for _ in 0..3 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            // Seed the wall-ID input the same way a typed value would land in
            // the panel's widget state, then press the real Bind button.
            ctx.data_mut(|d| {
                d.insert_temp(Id::new(("annotation_bind_wall", "dialog", dimension)), wall);
            });
            assert!(click(
                &ctx,
                &mut app,
                Id::new(("annotation_bind", "dialog", dimension))
            ));
            let draft = app.element_settings.clone().unwrap();
            let Shape::Drafting { spec } = &draft.shape else {
                panic!()
            };
            let crate::drafting::DraftingGeometry::Annotation { spec } = &spec.geometry else {
                panic!()
            };
            assert_eq!(spec.mode, crate::annotation::AnnotationMode::Associative);
            // The shared settings transaction commits one atomic change; the
            // dialog's OK button additionally closes the panel, so the test
            // mirrors that pair.
            app.apply_element_settings().unwrap();
            app.element_settings = None;
            assert_eq!(
                spec_of(&app).mode,
                crate::annotation::AnnotationMode::Associative
            );
            assert_eq!(app.host.document.editor.undo.len(), 1);
            // Detach through the same panel freezes the current endpoints.
            let draft = app
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == dimension)
                .unwrap()
                .clone();
            app.element_settings = Some(draft);
            for _ in 0..3 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            assert!(click(
                &ctx,
                &mut app,
                Id::new(("annotation_detach", "dialog", dimension))
            ));
            app.apply_element_settings().unwrap();
            app.element_settings = None;
            let spec = spec_of(&app);
            assert_eq!(spec.mode, crate::annotation::AnnotationMode::Static);
            if let crate::annotation::AnnotationGeometry::Linear { end, source, .. } =
                &spec.geometry
            {
                assert!(source.is_none());
                assert!((end.x - 8.).abs() < 1e-9);
            } else {
                panic!()
            }
            // The baseline (static dimension, untouched wall) is restorable.
            app.host.document.editor.undo();
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
        }
    }
}

// Interactive schedule panel event tests; included by ui_tests.rs so the
// shared headless helpers are in scope.
mod schedule_panel {
    use super::*;

    fn fixture(language: UiLanguage) -> (Context, AtelierApp) {
        let (ctx, mut app) = setup();
        app.language = language;
        let mut editor = Editor::new(Project::default());
        editor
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
        (ctx, app)
    }

    fn click(ctx: &Context, app: &mut AtelierApp, id: &str) -> bool {
        let rect = ctx.data(|d| d.get_temp::<Rect>(Id::new(id)));
        let Some(rect) = rect else {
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

    #[test]
    fn schedule_panel_creates_renames_and_cancels_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = fixture(language);
            let before = app.host.document.editor.project.clone();
            app.schedule_ui.open = true;
            for _ in 0..3 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            // New schedule through the real button; one shared undo entry.
            assert!(click(&ctx, &mut app, "schedule_new"));
            assert_eq!(app.host.document.editor.project.schedules.len(), 1);
            assert_eq!(app.host.document.editor.undo.len(), 1);
            let mass = app.host.document.editor.project.elements[0].id;
            let original_name = app.host.document.editor.project.elements[0].name.clone();
            // The revision bump makes the next frame recompute the table and
            // expose the row name button rect.
            for _ in 0..3 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            let row_rect = ctx.data(|d| d.get_temp::<Rect>(Id::new(("schedule_row", mass))));
            assert!(row_rect.is_some(), "schedule table lists the mass row");
            // Cancel path: draft, then a real Escape event, model untouched.
            app.schedule_ui.rename = Some((mass, "新名称".into()));
            let draft_revision = app.host.document.editor.revision;
            layers_frame_output(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
            assert!(app.schedule_ui.rename.is_none());
            assert_eq!(app.host.document.editor.revision, draft_revision);
            assert_eq!(
                app.host.document.editor.project.elements[0].name,
                original_name
            );
            // Commit path through the real Apply button; the draft text is the
            // same string the focused TextEdit would hold after typing.
            app.schedule_ui.rename = Some((mass, "新名称".into()));
            for _ in 0..3 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            assert!(click(&ctx, &mut app, "schedule_apply"));
            assert!(app.schedule_ui.rename.is_none());
            assert_eq!(app.host.document.editor.project.elements[0].name, "新名称");
            assert_eq!(app.host.document.editor.undo.len(), 2);
            app.host.document.editor.undo();
            assert_eq!(
                app.host.document.editor.project.elements[0].name,
                original_name
            );
            // Invalid rename keeps the draft and never touches the model.
            app.schedule_ui.rename = Some((mass, "  ".into()));
            for _ in 0..2 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            assert!(click(&ctx, &mut app, "schedule_apply"));
            assert_eq!(
                app.host.document.editor.project.elements[0].name,
                original_name
            );
            assert!(app.schedule_ui.rename.is_some());
            assert_eq!(app.host.document.editor.undo.len(), 1);
            // Persistence: the saved definition survives storage roundtrip.
            assert_eq!(
                crate::model::ModelAdapter::import(
                    &crate::storage::JsonAdapter,
                    &crate::model::ModelAdapter::export(
                        &crate::storage::JsonAdapter,
                        &app.host.document.editor.project
                    )
                    .unwrap()
                )
                .unwrap()
                .schedules
                .len(),
                1
            );
        }
    }
}

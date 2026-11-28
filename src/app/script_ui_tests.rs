#[test]
fn script_proposal_review_confirm_cancel_is_bilingual_and_uses_shared_history() {
    use sha2::{Digest, Sha256};
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        for plan in [true, false] {
            let (ctx, mut app) = setup();
            app.language = language;
            app.view = if plan { View::Plan } else { View::Model };
            let root = std::env::temp_dir().join(format!(
                "oa-script-ui-{}",
                &storage::new_document_identity()[..16]
            ));
            app.host
                .configure_operation_journal(Some(root.clone()))
                .unwrap();
            let source = "def build(ctx,p): pass\n";
            let create = || {
                let editor = &app.host.document.editor;
                app.host.operations.borrow_mut().authorize_current(editor);
                let reader =
                    crate::automation::ReadService::new(app.host.operation_target().instance_id);
                let request=serde_json::from_value(serde_json::json!({"target":reader.target(editor),"expected_revision":editor.revision,
                    "expected_context_revision":reader.context_revision(editor),"source":{"version":1,"run_id":storage::new_document_identity(),"source":source,
                    "source_sha256":format!("{:x}",Sha256::digest(source.as_bytes())),"parameters":{"height_m":18},"input_sha256":"a".repeat(64),"assumptions":[]},
                    "change":{"version":1,"creates":[{"name":"building_1","story":editor.story,"layer":0,"material":"concrete","geometry":{"type":"concept_mass","outline":[{"x":0,"y":0},{"x":8,"y":0},{"x":8,"y":6},{"x":0,"y":6}],"height":18}}]}})).unwrap();
                app.host
                    .operations
                    .borrow_mut()
                    .prepare_script(editor, request)
            };
            let prepared = create();
            assert!(prepared.get("error").is_none(), "{prepared}");
            let before = app.host.document.editor.project.clone();
            app.script_preview_id = Some(prepared["result"]["preview_id"].as_str().unwrap().into());
            for _ in 0..3 {
                layers_frame_output(&ctx, &mut app, vec![]);
            }
            let out = layers_frame_output(&ctx, &mut app, vec![]);
            assert!(
                text_center(
                    &out.shapes,
                    language.translate("Floor plan proposal preview")
                )
                .is_some()
            );
            assert!(text_center(&out.shapes, language.translate("3D proposal preview")).is_some());
            assert_eq!(
                app.host.document.editor.project, before,
                "rendering script preview wrote model"
            );
            let at =
                text_center(&out.shapes, language.translate("Confirm script proposal")).unwrap();
            layers_click(&ctx, &mut app, at);
            assert_eq!(
                app.host.document.editor.project.script_records.len(),
                before.script_records.len() + 1,
                "{}",
                app.automation_feedback
            );
            assert_eq!(
                app.host.document.editor.project.elements.len(),
                before.elements.len() + 1
            );
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project.elements, before.elements);
            assert_eq!(
                app.host.document.editor.project.script_records,
                before.script_records
            );
            app.host.document.editor.redo();
            assert_eq!(
                app.host.document.editor.project.script_records.len(),
                before.script_records.len() + 1
            );
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

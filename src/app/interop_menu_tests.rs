mod interop_menu_product_path {
    use super::*;
    use crate::app::interop_menu::{
        INTEROP_IMPORT_ITEM_COUNT, INTEROP_MENU, InteropAction, interop_action_for_label,
        interop_labels,
    };

    fn interop_frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) -> egui::FullOutput {
        let language = app.language;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520., 680.))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let viewport_ctx = ui.ctx().clone();
            app.render_interop_menu(ui, language, &viewport_ctx);
        });
        output.textures_delta.clear();
        output
    }

    fn click_interop(ctx: &Context, app: &mut AtelierApp, label: &str) {
        let out = interop_frame(ctx, app, vec![]);
        let pos = text_center(&out.shapes, app.language.translate(label)).expect(label);
        interop_frame(ctx, app, vec![Event::PointerMoved(pos)]);
        interop_frame(
            ctx,
            app,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        interop_frame(
            ctx,
            app,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
    }

    #[test]
    fn interop_menu_registry_orders_real_imports_and_removes_export_placeholder() {
        assert_eq!(INTEROP_IMPORT_ITEM_COUNT, 3);
        assert_eq!(INTEROP_MENU[0].label, "Import IFC…");
        assert_eq!(INTEROP_MENU[0].action, InteropAction::ImportIfc);
        assert_eq!(INTEROP_MENU[1].label, "Import DWG / DXF…");
        assert_eq!(INTEROP_MENU[1].action, InteropAction::ImportCad);
        assert_eq!(INTEROP_MENU[2].label, "Import SKP…");
        assert_eq!(INTEROP_MENU[2].action, InteropAction::ImportSkp);
        assert!(
            !INTEROP_MENU
                .iter()
                .any(|item| item.label == "Import / Export IFC…")
        );
        assert_eq!(
            interop_labels(),
            INTEROP_MENU
                .iter()
                .map(|item| item.label)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            interop_action_for_label("Import IFC…"),
            Some(InteropAction::ImportIfc)
        );
        assert_eq!(
            interop_action_for_label("Import DWG / DXF…"),
            Some(InteropAction::ImportCad)
        );
        assert_eq!(
            interop_action_for_label("Import SKP…"),
            Some(InteropAction::ImportSkp)
        );
        for item in &INTEROP_MENU[INTEROP_IMPORT_ITEM_COUNT..] {
            assert_eq!(
                interop_action_for_label(item.label),
                Some(InteropAction::Preview(item.label))
            );
        }
        assert_eq!(interop_action_for_label("Unknown…"), None);
    }

    #[test]
    fn interop_menu_clicks_trigger_real_importers_and_preview_for_placeholders() {
        let (ctx, mut app) = setup();
        app.ifc_import.file_choices.push_back(None);
        let before = app.host.document.editor.project.clone();
        click_interop(&ctx, &mut app, "Import IFC…");
        assert_eq!(app.ifc_import.picker_requests, 1);
        assert!(app.command_dialog.is_none());
        assert_eq!(app.host.document.editor.project, before);

        let (ctx, mut app) = setup();
        app.cad_ui.file_choices.push_back(None);
        click_interop(&ctx, &mut app, "Import DWG / DXF…");
        assert_eq!(app.cad_ui.picker_requests, 1);
        assert!(app.command_dialog.is_none());
        assert_eq!(app.host.document.editor.project, before);

        let (ctx, mut app) = setup();
        app.skp_import.file_choices.push_back(None);
        click_interop(&ctx, &mut app, "Import SKP…");
        assert_eq!(app.skp_import.picker_requests, 1);
        assert!(app.command_dialog.is_none());
        assert_eq!(app.host.document.editor.project, before);

        let (ctx, mut app) = setup();
        click_interop(&ctx, &mut app, "IFC Project Manager…");
        assert_eq!(
            app.command_dialog.as_deref(),
            Some("IFC Project Manager…"),
            "placeholder must still open the shared preview dialog"
        );
        assert_eq!(app.ifc_import.picker_requests, 0);
        assert_eq!(app.cad_ui.picker_requests, 0);
        assert_eq!(app.skp_import.picker_requests, 0);
    }

    #[test]
    fn interop_menu_labels_exist_in_both_locale_packs_with_translated_chinese() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let en: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("locales/en.json")).unwrap())
                .unwrap();
        let zh: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("locales/zh-CN.json")).unwrap(),
        )
        .unwrap();
        for item in INTEROP_MENU {
            assert!(
                en.get(item.label)
                    .and_then(|value| value.as_str())
                    .is_some(),
                "missing English locale key: {}",
                item.label
            );
            let zh_value = zh
                .get(item.label)
                .and_then(|value| value.as_str())
                .unwrap_or_else(|| panic!("missing Chinese locale key: {}", item.label));
            assert!(
                zh_value.chars().any(|c| !c.is_ascii()),
                "Chinese translation must not be identical English text: {}",
                item.label
            );
        }
    }
}

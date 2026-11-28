fn material_settings_frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) {
    let mut out = ctx.run_ui(
        RawInput {
            focused: true,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
            events,
            ..Default::default()
        },
        |ui| app.gsm_object_dialogs(ui.ctx()),
    );
    out.textures_delta.clear();
}
fn material_settings_click(ctx: &Context, app: &mut AtelierApp, point: Pos2) {
    material_settings_frame(ctx, app, vec![Event::PointerMoved(point)]);
    for pressed in [true, false] {
        material_settings_frame(
            ctx,
            app,
            vec![
                Event::PointerMoved(point),
                Event::PointerButton {
                    pos: point,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}
#[test]
fn cmd_t_material_combo_changes_real_part_and_cancel_is_noncommitting_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        for confirm in [false, true] {
            let (ctx, mut app, id) = setup();
            app.language = language;
            let element = &mut app.host.document.editor.project.elements[0];
            let Shape::GsmObject { spec } = &mut element.shape else {
                panic!()
            };
            let mut d = spec.bundle.definition().clone();
            let mut parameter = d.parameters[0].clone();
            parameter.name = "top".into();
            parameter.description = "Table top".into();
            parameter.kind = "Material".into();
            parameter.value = None;
            parameter.raw_value = "14".into();
            d.parameters = vec![parameter];
            d.scripts
                .insert("Script_3D".into(), "MATERIAL top\nBLOCK 2,1,0.8".into());
            d.scripts.insert("Script_2D".into(), "RECT2 0,0,2,1".into());
            spec.bundle = Arc::new(
                gsm::instance::Bundle::new(d, Default::default(), spec.bundle.source().clone())
                    .unwrap(),
            );
            app.host.document.editor.set_tool(Tool::Select);
            app.host.document.editor.set_selection(vec![id]);
            let before = app.host.document.editor.project.clone();
            app.gsm_open_object_settings();
            app.gsm_ui.settings_group = 2;
            for _ in 0..3 {
                material_settings_frame(&ctx, &mut app, vec![]);
            }
            let combo = ctx
                .data(|data| data.get_temp::<Rect>(Id::new(("gsm_material_combo", "top"))))
                .unwrap();
            material_settings_click(&ctx, &mut app, combo.center());
            for _ in 0..3 {
                material_settings_frame(&ctx, &mut app, vec![]);
            }
            let tab = ctx
                .data(|data| data.get_temp::<Rect>(Id::new("surface_project_tab")))
                .unwrap();
            material_settings_click(&ctx, &mut app, tab.center());
            for _ in 0..3 {
                material_settings_frame(&ctx, &mut app, vec![]);
            }
            let choice = ctx
                .data(|data| data.get_temp::<Rect>(Id::new(("surface_choice", Material::Timber.0))))
                .unwrap();
            material_settings_click(&ctx, &mut app, choice.center());
            for _ in 0..3 {
                material_settings_frame(&ctx, &mut app, vec![]);
            }
            let draft = app.host.object_tool.draft.as_ref().unwrap();
            assert_eq!(
                draft.value.instance.material_bindings["top"],
                Material::Timber
            );
            assert!(
                draft
                    .value
                    .instance
                    .evaluate()
                    .unwrap()
                    .triangle_materials
                    .iter()
                    .all(|id| *id == Some(Material::Timber))
            );
            assert_eq!(app.host.document.editor.project, before);
            let button = ctx
                .data(|data| {
                    data.get_temp::<Rect>(Id::new(if confirm {
                        "gsm_settings_ok"
                    } else {
                        "gsm_settings_cancel"
                    }))
                })
                .unwrap();
            material_settings_click(&ctx, &mut app, button.center());
            assert!(!app.host.object_tool.open, "{}", app.gsm_ui.error);
            if confirm {
                assert_eq!(app.host.document.editor.undo.len(), 1);
                let saved = storage::JsonAdapter
                    .export(&app.host.document.editor.project)
                    .unwrap();
                use crate::model::ModelAdapter;
                assert_eq!(
                    storage::JsonAdapter.import(&saved).unwrap(),
                    app.host.document.editor.project
                );
                app.host.document.editor.undo();
                assert_eq!(app.host.document.editor.project, before);
                app.host.document.editor.redo();
                let Shape::GsmObject { spec } = &app.host.document.editor.project.elements[0].shape
                else {
                    panic!()
                };
                assert_eq!(spec.material_bindings["top"], Material::Timber);
            } else {
                assert_eq!(app.host.document.editor.project, before);
                assert!(app.host.document.editor.undo.is_empty());
            }
        }
    }
}

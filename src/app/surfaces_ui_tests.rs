mod zone_surfaces_product_path {
    use super::*;
    fn press(ctx: &Context, app: &mut AtelierApp, key: &str) {
        for _ in 0..4 {
            layers_frame_output(ctx, app, vec![]);
        }
        let out = layers_frame_output(ctx, app, vec![]);
        let at = out
            .shapes
            .iter()
            .rev()
            .find_map(|s| {
                text_center(std::slice::from_ref(s), app.language.translate(key))
                    .filter(|p| s.clip_rect.contains(*p))
            })
            .unwrap_or_else(|| panic!("Missing product control {key}"));
        layers_click(ctx, app, at);
    }
    #[test]
    fn hidden_line_style_and_line_width_controls_commit_bilingual_without_geometry_change() {
        use crate::view_settings::{LINE_WIDTH_PX_OPTIONS, Model3dStyle};
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = setup();
            app.language = language;
            app.view = View::Model;
            app.host.document.editor.set_selection(vec![]);
            let before = app.host.document.editor.project.clone();
            press(&ctx, &mut app, "Hidden Line");
            assert_eq!(
                app.host.document.editor.project.plan_options.model_3d_style,
                Model3dStyle::HiddenLine
            );
            assert_eq!(app.host.document.editor.project.elements, before.elements);
            app.apply_line_width_px(5);
            assert_eq!(
                app.host.document.editor.project.plan_options.line_width_px,
                5
            );
            app.apply_line_width_px(9);
            assert_eq!(
                app.host.document.editor.project.plan_options.line_width_px, 5,
                "out-of-range width clamps to 5 px"
            );
            for width_px in LINE_WIDTH_PX_OPTIONS {
                app.apply_line_width_px(width_px);
                assert_eq!(
                    app.host.document.editor.project.plan_options.line_width_px,
                    width_px
                );
            }
            press(&ctx, &mut app, "Wireframe");
            assert_eq!(
                app.host.document.editor.project.plan_options.model_3d_style,
                Model3dStyle::Wireframe
            );
            press(&ctx, &mut app, "Shaded with edges");
            assert_eq!(
                app.host.document.editor.project.plan_options.model_3d_style,
                Model3dStyle::ShadedWithEdges
            );
        }
    }

    #[test]
    fn zone_surfaces_canvas_controls_freeze_targets_cancel_commit_undo_and_restore_bilingual() {
        use crate::model::ModelAdapter;
        use crate::view_settings::Model3dStyle;
        use crate::zones::{ZoneSpec, surfaces::ZoneSurface};
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = setup();
            let root = std::env::temp_dir().join(format!(
                "oa-surface-ui-{}",
                storage::new_document_identity()
            ));
            app.host
                .configure_operation_journal(Some(root.join("journal")))
                .unwrap();
            app.language = language;
            app.view = View::Model;
            for x in [0., 12.] {
                app.host
                    .document
                    .editor
                    .place_zone(ZoneSpec {
                        surface: Default::default(),
                        purpose: "concept".into(),
                        outline: vec![
                            Point::new(x, 0.),
                            Point::new(x + 10., 0.),
                            Point::new(x + 8., 8.),
                            Point::new(x, 6.),
                        ],
                        holes: vec![],
                        height: 3.,
                        bottom_offset: 0.,
                        label_position: None,
                    })
                    .unwrap();
            }
            app.host.document.editor.set_selection(vec![]);
            let before = app.host.document.editor.project.clone();
            press(&ctx, &mut app, "Wireframe");
            assert_eq!(
                app.host.document.editor.project.plan_options.model_3d_style,
                Model3dStyle::Wireframe
            );
            press(&ctx, &mut app, "Shaded with edges");
            press(&ctx, &mut app, "Display");
            press(&ctx, &mut app, "Randomize space surfaces");
            assert!(app.process_ui.preview.is_some());
            assert_eq!(app.host.document.editor.project, before);
            press(&ctx, &mut app, "Cancel design proposal");
            assert!(app.process_ui.preview.is_none());
            assert_eq!(app.host.document.editor.project, before);
            press(&ctx, &mut app, "Display");
            press(&ctx, &mut app, "Randomize space surfaces");
            let ids: Vec<_> = app
                .process_ui
                .preview
                .as_ref()
                .unwrap()
                .delta
                .elements
                .iter()
                .map(|e| e.id)
                .collect();
            assert_eq!(ids.len(), 2);
            // Selection is context, never authorization to retarget the frozen preview.
            app.host.document.editor.set_selection(vec![ids[0]]);
            press(&ctx, &mut app, "Confirm design change");
            assert!(app.process_ui.preview.is_none(), "{}", app.process_ui.error);
            let colored = app.host.document.editor.project.clone();
            for e in &colored.elements {
                let Shape::Zone { spec } = &e.shape else {
                    panic!()
                };
                assert!(matches!(spec.surface, ZoneSurface::Surface { .. }));
            }
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.host.document.editor.redo();
            assert_eq!(app.host.document.editor.project, colored);
            let bytes = storage::JsonAdapter.export(&colored).unwrap();
            assert_eq!(storage::JsonAdapter.import(&bytes).unwrap(), colored);
            // A user write after preparation invalidates the proposal rather than silently refreshing it.
            app.host.document.editor.set_selection(vec![]);
            press(&ctx, &mut app, "Display");
            press(&ctx, &mut app, "Randomize space surfaces");
            let e = app.host.document.editor.project.elements[0].clone();
            let mut changed = e.clone();
            changed.name = "User edit".into();
            app.host.document.editor.replace_element(changed).unwrap();
            assert!(app.process_commit_proposal().is_err());
            assert_eq!(
                app.host.document.editor.project.elements[0].name,
                "User edit"
            );
            // A surface label cannot authorize a geometry edit in a standalone project.
            app.process_ui.preview = None;
            let mut forged = app.host.document.editor.project.elements[0].clone();
            let Shape::Zone { spec } = &mut forged.shape else {
                panic!()
            };
            spec.height += 1.;
            let editor = &app.host.document.editor;
            let change = editor
                .prepare_change(
                    editor.revision,
                    vec![crate::command::ModelCommand::UpdateElement { element: forged }],
                )
                .unwrap();
            let response = app.host.confirm_task_prepared(
                app.host.context(),
                &storage::new_document_identity(),
                "Assign space surfaces",
                std::rc::Rc::new(change),
            );
            assert_eq!(response["error"]["code"], "DESIGN_TASK_MISMATCH");
            app.process_ui.preview = None;
            app.host
                .document
                .editor
                .project
                .edit_state
                .locked
                .insert(ids[0]);
            let protected = app.host.document.editor.project.clone();
            press(&ctx, &mut app, "Display");
            press(&ctx, &mut app, "Randomize space surfaces");
            assert!(app.process_ui.preview.is_none());
            assert!(!app.process_ui.error.is_empty());
            assert_eq!(app.host.document.editor.status, app.process_ui.error);
            assert_eq!(
                app.host.document.editor.project, protected,
                "no partial assignment when one space is protected"
            );
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

mod surface_library_product_path {
    use super::*;

    fn press(ctx: &Context, app: &mut AtelierApp, key: &str) {
        for _ in 0..3 {
            layers_frame_output(ctx, app, vec![]);
        }
        let out = layers_frame_output(ctx, app, vec![]);
        let at = out
            .shapes
            .iter()
            .rev()
            .find_map(|s| {
                text_center(std::slice::from_ref(s), app.language.translate(key))
                    .filter(|p| s.clip_rect.contains(*p))
            })
            .unwrap_or_else(|| panic!("Missing product control {key}"));
        layers_click(ctx, app, at);
    }

    #[test]
    fn surface_dialog_lists_ac_colours_new_ok_undo_and_chinese_labels() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = setup();
            app.language = language;
            app.open_surface_attributes();
            // This case tests the project palette independently of local user assets.
            app.surface_attributes
                .as_mut()
                .unwrap()
                .isolate_project_palette();
            let mut rendered = Vec::new();
            for _ in 0..2 {
                let out = layers_frame_output(&ctx, &mut app, vec![]);
                collect_text(&out.shapes, &mut rendered);
            }
            for key in ["Concrete", "Glass", "Paving", "Transparency"] {
                let label = language.translate(key);
                assert!(
                    rendered.iter().any(|text| text.contains(&label)),
                    "missing {label} in {language:?}"
                );
            }
            if language == UiLanguage::SimplifiedChinese {
                assert!(rendered.iter().any(|text| text.contains("玻璃")));
            }
            press(&ctx, &mut app, "New surface");
            assert_eq!(
                app.surface_attributes
                    .as_ref()
                    .unwrap()
                    .draft
                    .surfaces
                    .len(),
                14
            );
            press(&ctx, &mut app, "OK");
            assert!(app.surface_attributes.is_none());
            assert_eq!(app.host.document.editor.project.surfaces.surfaces.len(), 14);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project.surfaces.surfaces.len(), 13);
        }
    }

    #[test]
    fn wall_and_mass_info_box_uses_the_same_library_names() {
        let (ctx, mut app) = setup();
        app.language = UiLanguage::SimplifiedChinese;
        app.host.document.editor.set_tool(Tool::Wall);
        app.host.document.editor.material = crate::surfaces::SurfaceId::Aluminium;
        for _ in 0..2 {
            layers_frame_output(&ctx, &mut app, vec![]);
        }
        let out = layers_frame_output(&ctx, &mut app, vec![]);
        let mut rendered = Vec::new();
        collect_text(&out.shapes, &mut rendered);
        assert!(
            rendered.iter().any(|text| text.contains("铝合金")),
            "{rendered:?}"
        );
        app.host.document.editor.set_tool(Tool::ConceptMass);
        app.host.document.editor.material = crate::surfaces::SurfaceId::Glass;
        for _ in 0..2 {
            layers_frame_output(&ctx, &mut app, vec![]);
        }
        let out = layers_frame_output(&ctx, &mut app, vec![]);
        let mut rendered = Vec::new();
        collect_text(&out.shapes, &mut rendered);
        assert!(
            rendered.iter().any(|text| text.contains("玻璃")),
            "{rendered:?}"
        );
    }

    #[test]
    fn zone_3d_display_defaults_hidden_switches_persists_and_preserves_2d_plan_zone() {
        use crate::view_settings::Zone3dDisplayMode;
        use crate::zones::ZoneSpec;
        let (ctx, mut app) = setup();
        let pref_dir =
            std::env::temp_dir().join(format!("oa-zone-pref-{}", storage::new_document_identity()));
        std::fs::create_dir_all(&pref_dir).unwrap();
        app.initialize_work_mode(&pref_dir);
        app.view = View::Model;
        let zone_id = app
            .host
            .document
            .editor
            .place_zone(ZoneSpec {
                surface: Default::default(),
                purpose: "living".into(),
                outline: vec![
                    Point::new(0., 0.),
                    Point::new(6., 0.),
                    Point::new(6., 5.),
                    Point::new(0., 5.),
                ],
                holes: vec![],
                height: 3.,
                bottom_offset: 0.,
                label_position: None,
            })
            .unwrap();
        // Default is Hidden (zero occlusion on open).
        assert_eq!(app.zone_3d_display, Zone3dDisplayMode::Hidden);
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .plan_options
                .zone_3d_display,
            Zone3dDisplayMode::Hidden
        );
        // 3-state switch persists to work-mode.json and updates Project PlanOptions.
        press(&ctx, &mut app, "Zones: Hidden");
        press(&ctx, &mut app, "Wireframe");
        assert_eq!(app.zone_3d_display, Zone3dDisplayMode::Wireframe);
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .plan_options
                .zone_3d_display,
            Zone3dDisplayMode::Wireframe
        );
        press(&ctx, &mut app, "Zones: Wireframe");
        press(&ctx, &mut app, "Translucent");
        assert_eq!(app.zone_3d_display, Zone3dDisplayMode::Translucent);
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .plan_options
                .zone_3d_display,
            Zone3dDisplayMode::Translucent
        );
        let reloaded =
            crate::workbench::preferences::load(&pref_dir.join("work-mode.json")).unwrap();
        assert_eq!(reloaded.zone_3d_display, Zone3dDisplayMode::Translucent);
        // 2D plan derivation / label stays completely intact in every 3D mode.
        let zone_el = app
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == zone_id)
            .unwrap()
            .clone();
        for mode in Zone3dDisplayMode::ALL {
            app.apply_zone_3d_display(mode);
            let derived = crate::zones::derive(&zone_el, 0.0).unwrap();
            assert!((derived.plan_area_m2 - 30.0).abs() < 1e-6);
            let Shape::Zone { spec } = &zone_el.shape else {
                panic!("expected Zone element");
            };
            let lp = spec.label_point();
            assert!(lp.x.is_finite() && lp.y.is_finite());
        }
        let _ = std::fs::remove_dir_all(&pref_dir);
    }
}

mod selection_settings_product_path {
    use super::*;
    use crate::model::OpeningKind;
    fn fixture() -> (Context, AtelierApp, Vec<u64>) {
        let (ctx, mut app) = setup();
        app.host.document.editor.project.elements.clear();
        for (x, thickness) in [(0., 0.2), (10., 0.4)] {
            app.host.document.editor.project.add(
                0,
                Material::Plaster,
                Shape::Wall {
                    start: Point::new(x, 0.),
                    end: Point::new(x + 4., 0.),
                    thickness,
                    height: 3.,
                },
            );
        }
        app.host.document.editor.project.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(0., 4.),
                max: Point::new(4., 8.),
                thickness: 0.25,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        let ids = app
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .map(|e| e.id)
            .collect();
        app.view = View::Plan;
        (ctx, app, ids)
    }

    #[test]
    fn selection_settings_cmd_a_filters_type_groups_and_keeps_tool_model_history() {
        let (ctx, mut app, ids) = fixture();
        app.host
            .document
            .editor
            .project
            .edit_state
            .groups
            .push(vec![ids[0], ids[2]]);
        app.host.document.editor.set_tool(Tool::Wall);
        let before = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        edit_shortcut_frame(&ctx, &mut app, Key::A, Modifiers::COMMAND);
        assert_eq!(app.host.document.editor.selection_ids(), ids[..2]);
        assert_eq!(app.host.document.editor.tool, Tool::Wall);
        assert_eq!(app.host.document.editor.project, before);
        assert_eq!(app.host.document.editor.revision, revision);
        assert!(app.host.document.editor.undo.is_empty());
        app.host.document.editor.set_tool(Tool::Slab);
        edit_shortcut_frame(&ctx, &mut app, Key::A, Modifiers::COMMAND);
        assert_eq!(app.host.document.editor.selection_ids(), vec![ids[2]]);
        app.host.document.editor.set_tool(Tool::Select);
        edit_shortcut_frame(&ctx, &mut app, Key::A, Modifiers::COMMAND);
        assert_eq!(app.host.document.editor.selection_ids(), ids);
    }

    #[test]
    fn selection_settings_cmd_t_mixed_uses_first_selected_not_sorted_or_active_tool() {
        for slab_first in [true, false] {
            let (ctx, mut app, ids) = fixture();
            let first = if slab_first { ids[2] } else { ids[1] };
            let second = if slab_first { ids[0] } else { ids[2] };
            app.host.document.editor.set_tool(Tool::Wall);
            app.host
                .document
                .editor
                .set_scoped_selection(vec![first], &ids);
            app.host
                .document
                .editor
                .toggle_scoped_selection(vec![second], &ids);
            edit_shortcut_frame(&ctx, &mut app, Key::T, Modifiers::COMMAND);
            assert_eq!(app.selection_settings.as_ref().unwrap().original.id, first);
            assert_eq!(app.selection_settings.as_ref().unwrap().count(), 1);
            if slab_first {
                assert_eq!(app.element_settings.as_ref().unwrap().id, first);
                assert!(app.wall_settings_dialog.is_none());
                let Shape::Slab { thickness, .. } =
                    &mut app.element_settings.as_mut().unwrap().shape
                else {
                    panic!()
                };
                *thickness = 0.6;
                app.apply_element_settings().unwrap();
                assert_eq!(
                    app.host.document.editor.project.elements[0].thickness(),
                    0.2
                );
                assert_eq!(
                    app.host.document.editor.project.elements[2].thickness(),
                    0.6
                );
            } else {
                assert_eq!(
                    app.wall_settings_dialog.as_ref().unwrap().mode,
                    crate::wall_ui::WallSettingsMode::Selected(first)
                );
                assert!(app.element_settings.is_none());
            }
            // Esc cancels the open draft, does not undo an earlier Apply.
            let before = app.host.document.editor.project.clone();
            edit_shortcut_frame(&ctx, &mut app, Key::Escape, Modifiers::NONE);
            assert!(app.element_settings.is_none() && app.wall_settings_dialog.is_none());
            assert_eq!(app.host.document.editor.project, before);
        }
    }

    #[test]
    fn selection_settings_wall_dialog_apply_updates_batch_once_in_both_languages() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, ids) = fixture();
            app.language = language;
            app.host.document.editor.set_selection(vec![ids[1], ids[0]]);
            app.open_element_settings();
            app.wall_settings_dialog.as_mut().unwrap().draft.height = 4.5;
            fn frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) -> egui::FullOutput {
                let mut out = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 900.))),
                        events,
                        ..Default::default()
                    },
                    |ui| app.wall_settings_dialog(ui.ctx()),
                );
                out.textures_delta.clear();
                out
            }
            for _ in 0..6 {
                frame(&ctx, &mut app, vec![]);
            }
            let output = frame(&ctx, &mut app, vec![]);
            let at =
                text_center(&output.shapes, language.translate("Apply")).expect("Apply visible");
            frame(&ctx, &mut app, vec![Event::PointerMoved(at)]);
            frame(
                &ctx,
                &mut app,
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
            frame(
                &ctx,
                &mut app,
                vec![
                    Event::PointerMoved(at),
                    Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed: false,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            assert_eq!(
                app.host.document.editor.undo.len(),
                1,
                "{:?}",
                app.wall_settings_dialog.as_ref().map(|d| &d.error)
            );
            assert!(
                app.host.document.editor.project.elements[..2]
                    .iter()
                    .all(|e| matches!(e.shape, Shape::Wall { height: 4.5, .. }))
            );
            assert_eq!(
                app.host.document.editor.project.elements[0].thickness(),
                0.2
            );
            assert_eq!(
                app.host.document.editor.project.elements[1].thickness(),
                0.4
            );
            assert!(app.wall_settings_dialog.is_some());
        }
    }

    #[test]
    fn selection_settings_model_and_split_all_stories_respect_active_pane() {
        let (ctx, mut app, ids) = fixture();
        let other = app.host.document.editor.project.add(
            1,
            Material::Plaster,
            Shape::Wall {
                start: Point::new(30., 0.),
                end: Point::new(34., 0.),
                thickness: 0.3,
                height: 3.,
            },
        );
        app.host.document.editor.set_tool(Tool::Wall);
        app.view = View::Split;
        app.all_stories = true;
        app.navigation.pane = viewport_navigation::Pane::Model;
        edit_shortcut_frame(&ctx, &mut app, Key::A, Modifiers::COMMAND);
        assert_eq!(
            app.host.document.editor.selection_ids(),
            vec![ids[0], ids[1], other]
        );
        app.navigation.pane = viewport_navigation::Pane::Plan;
        edit_shortcut_frame(&ctx, &mut app, Key::A, Modifiers::COMMAND);
        assert_eq!(app.host.document.editor.selection_ids(), ids[..2]);
        app.view = View::Model;
        app.all_stories = false;
        edit_shortcut_frame(&ctx, &mut app, Key::A, Modifiers::COMMAND);
        assert_eq!(app.host.document.editor.selection_ids(), ids[..2]);
    }
    #[test]
    fn selection_settings_cmd_a_all_existing_creation_families() {
        let (ctx, mut app, _) = fixture();
        let e = &mut app.host.document.editor;
        e.place_column(Point::new(1., 1.)).unwrap();
        e.place_beam(Point::new(0., 2.), Point::new(5., 2.))
            .unwrap();
        e.place_opening(OpeningKind::Door, Point::new(1., 0.), 0.01)
            .unwrap();
        e.place_opening(OpeningKind::Window, Point::new(3., 0.), 0.01)
            .unwrap();
        e.place_stair(crate::stairs::StairSpec {
            start: Point::new(0., 10.),
            end: Point::new(5., 10.),
            ..Default::default()
        })
        .unwrap();
        e.place_roof(crate::roof::RoofSpec {
            contour: None,
            pivot_start: Point::new(0., 0.),
            pivot_end: Point::new(4., 0.),
            rise_left: true,
            min: Point::new(0., 0.),
            max: Point::new(4., 4.),
            pitch: 20.,
            thickness: 0.2,
            pivot_offset: 3.,
        })
        .unwrap();
        let outline = vec![
            Point::new(20., 0.),
            Point::new(24., 0.),
            Point::new(24., 4.),
            Point::new(20., 4.),
        ];
        e.project.add(
            0,
            Material::Plaster,
            Shape::ConceptMass {
                spec: crate::concept_mass::ConceptMassSpec {
                    outline: outline.clone(),
                    height: 6.,
                    ..Default::default()
                },
            },
        );
        e.project.add(
            0,
            Material::Plaster,
            Shape::Zone {
                spec: crate::zones::ZoneSpec {
                    surface: Default::default(),
                    purpose: "room".into(),
                    outline,
                    holes: vec![],
                    height: 3.,
                    bottom_offset: 0.,
                    label_position: None,
                },
            },
        );
        e.project.add(
            0,
            Material::Plaster,
            Shape::Polyline {
                points: vec![Point::new(0., 20.), Point::new(5., 20.)],
                arcs: vec![],
            },
        );
        e.project.validate().unwrap();
        let original = e.project.clone();
        app.host.document.editor = Editor::new(original.clone());
        for (tool, kind) in [
            (Tool::Wall, "Wall"),
            (Tool::Slab, "Slab"),
            (Tool::Column, "Column"),
            (Tool::Beam, "Beam"),
            (Tool::Roof, "Roof"),
            (Tool::Stair, "Stair"),
            (Tool::Door, "Door"),
            (Tool::Window, "Window"),
            (Tool::ConceptMass, "Concept mass"),
            (Tool::Zone, "Zone"),
            (Tool::Polyline, "Polyline"),
        ] {
            app.host.document.editor.set_tool(tool);
            edit_shortcut_frame(&ctx, &mut app, Key::A, Modifiers::COMMAND);
            let selected = app.host.document.editor.selection_ids();
            let expected = original
                .elements
                .iter()
                .filter(|e| e.kind() == kind)
                .map(|e| e.id)
                .collect::<Vec<_>>();
            assert!(!expected.is_empty(), "{kind}");
            assert_eq!(selected, expected, "{kind}");
            assert_eq!(app.host.document.editor.tool, tool);
            assert_eq!(app.host.document.editor.project, original);
            assert!(app.host.document.editor.undo.is_empty());
        }
    }
}

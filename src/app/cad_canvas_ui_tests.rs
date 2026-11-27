fn cad_plan_frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) -> egui::FullOutput {
    let mut out = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 760.))),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| {
            app.shortcuts(ctx);
            egui::CentralPanel::default().show(ui, |ui| {
                ctx.data_mut(|d| {
                    d.insert_temp(Id::new("cad_test_canvas"), ui.available_rect_before_wrap())
                });
                app.plan(ui);
            });
            app.cad_window(ctx);
            app.reshape_dialog(ctx);
            app.autosave_recovery(ctx);
        },
    );
    out.textures_delta.clear();
    out
}
fn cad_plan_click(ctx: &Context, app: &mut AtelierApp, p: Pos2) {
    cad_plan_frame(ctx, app, vec![Event::PointerMoved(p)]);
    for pressed in [true, false] {
        cad_plan_frame(
            ctx,
            app,
            vec![Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }],
        );
    }
}
fn cad_canvas_button(ctx: &Context, app: &mut AtelierApp, label: &str) {
    for _ in 0..3 {
        cad_plan_frame(ctx, app, vec![]);
    }
    let out = cad_plan_frame(ctx, app, vec![]);
    let p = text(&out.shapes, app.language.translate(label))
        .unwrap_or_else(|| panic!("missing CAD button {label}"));
    cad_plan_click(ctx, app, p);
}
fn cad_canvas_setup(language: UiLanguage) -> (Context, AtelierApp, PathBuf, u64) {
    let (ctx, mut app, root, worksheet) = trace_fixture(language);
    assert!(app.enter_worksheet(worksheet));
    app.drawings_ui.fit_pending = None;
    app.host.document.editor.set_tool(Tool::Select);
    app.trace.enabled = false;
    app.plan_center = Point::new(6., 5.);
    app.plan_scale = 60.;
    app.host.document.editor.mark_saved();
    for _ in 0..4 {
        cad_plan_frame(&ctx, &mut app, vec![]);
    }
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    let u = &app.host.document.editor.project.drawings.cad_underlays[0];
    let p = app.screen(r, u.transform.world([51100., 70300.]));
    assert!(
        app.cad_canvas_hit(app.world(r, p)).is_some(),
        "fixture source geometry"
    );
    cad_plan_click(&ctx, &mut app, p);
    assert!(
        app.cad_ui.canvas_selected,
        "normal canvas must select locked CAD as a whole; tool={:?} view={:?} drafting={} status={}",
        app.host.document.editor.tool,
        app.view,
        app.drafting_ui.active.is_some(),
        app.host.document.editor.status
    );
    (ctx, app, root, worksheet)
}
#[test]
fn cad_canvas_delete_keys_menu_and_palette_share_undoable_command_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        for entry in 0..4 {
            let (ctx, mut app, root, _) = cad_canvas_setup(language);
            // Saved explicit locks remain protected; import defaults are tested in cad_reference.
            cad_plan_frame(
                &ctx,
                &mut app,
                vec![Event::Key {
                    key: Key::Delete,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            assert_eq!(
                app.host
                    .document
                    .editor
                    .project
                    .drawings
                    .cad_underlays
                    .len(),
                1
            );
            assert_eq!(app.host.document.editor.status, "CAD placement is locked");
            cad_plan_frame(
                &ctx,
                &mut app,
                vec![Event::Key {
                    key: Key::Delete,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            cad_canvas_button(&ctx, &mut app, "Unlock");
            let before = app.host.document.editor.project.clone();
            let undo = app.host.document.editor.undo.len();
            match entry {
                0 | 1 => {
                    cad_plan_frame(
                        &ctx,
                        &mut app,
                        vec![Event::Key {
                            key: if entry == 0 {
                                Key::Delete
                            } else {
                                Key::Backspace
                            },
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Modifiers::NONE,
                        }],
                    );
                }
                2 => app.dispatch_edit("Delete"),
                _ => cad_canvas_button(&ctx, &mut app, "Delete"),
            }
            assert!(
                app.host
                    .document
                    .editor
                    .project
                    .drawings
                    .cad_underlays
                    .is_empty()
            );
            assert_eq!(
                app.host.document.editor.project.drawings.cad_sources,
                before.drawings.cad_sources
            );
            assert_eq!(
                app.host.document.editor.project.drawings.worksheets,
                before.drawings.worksheets
            );
            assert_eq!(app.host.document.editor.undo.len(), undo + 1);
            app.dispatch_edit("Undo");
            assert_eq!(app.host.document.editor.project, before);
            app.dispatch_edit("Redo");
            let saved = root.join("deleted.json");
            app.save_project_to(saved.to_str().unwrap()).unwrap();
            let restored = crate::storage::load(&saved).unwrap();
            assert!(restored.drawings.cad_underlays.is_empty());
            assert_eq!(
                restored.drawings.cad_sources.len(),
                before.drawings.cad_sources.len()
            );
            for (saved, original) in restored
                .drawings
                .cad_sources
                .iter()
                .zip(&before.drawings.cad_sources)
            {
                assert_eq!(saved.id, original.id);
                assert_eq!(saved.original.sha256, original.original.sha256);
                assert_eq!(saved.dxf.sha256, original.dxf.sha256);
                assert_eq!(saved.parsed.sha256, original.parsed.sha256);
                assert!(
                    saved.data.is_some(),
                    "retained source can still be independently read"
                );
            }
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
#[test]
fn cad_canvas_selection_unlock_move_preview_cancel_and_undo_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, root, _) = cad_canvas_setup(language);
        assert!(!app.edit_command_enabled("Drag"));
        assert!(app.edit_command_enabled("Unlock"));
        cad_canvas_button(&ctx, &mut app, "Unlock");
        assert!(!app.host.document.editor.project.drawings.cad_underlays[0].locked);
        let before = serde_json::to_value(&app.host.document.editor.project).unwrap();
        let undo = app.host.document.editor.undo.len();
        let revision = app.host.document.editor.revision;
        cad_canvas_button(&ctx, &mut app, "Drag");
        let r = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
            .unwrap();
        let start = r.center();
        let end = start + vec2(90., -60.);
        cad_plan_click(&ctx, &mut app, start);
        cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(end)]);
        assert!(app.cad_ui.edit.as_ref().unwrap().candidate.is_some());
        assert_eq!(
            serde_json::to_value(&app.host.document.editor.project).unwrap(),
            before
        );
        assert_eq!(app.host.document.editor.revision, revision);
        assert_eq!(app.host.document.editor.undo.len(), undo);
        cad_plan_frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(app.cad_ui.edit.is_none());
        assert_eq!(
            serde_json::to_value(&app.host.document.editor.project).unwrap(),
            before
        );
        cad_plan_frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        cad_canvas_button(&ctx, &mut app, "Drag");
        cad_plan_click(&ctx, &mut app, start);
        cad_plan_click(&ctx, &mut app, end);
        let u = &app.host.document.editor.project.drawings.cad_underlays[0];
        assert!((u.transform.xy.x - 6.5).abs() < 1e-8);
        assert!((u.transform.xy.y - 5.).abs() < 1e-8);
        assert_eq!(app.host.document.editor.undo.len(), undo + 1);
        app.dispatch_edit("Undo");
        assert_eq!(
            serde_json::to_value(&app.host.document.editor.project).unwrap(),
            before
        );
        app.dispatch_edit("Redo");
        let saved = root.join("moved.json");
        app.save_project_to(saved.to_str().unwrap()).unwrap();
        assert_eq!(
            crate::storage::load(&saved).unwrap().drawings.cad_underlays,
            app.host.document.editor.project.drawings.cad_underlays
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn cad_canvas_edit_rejects_stale_view_and_does_not_select_trace_reference() {
    let (ctx, mut app, root, worksheet) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    cad_canvas_button(&ctx, &mut app, "Rotate");
    assert!(app.cad_ui.edit.is_some());
    app.host.document.editor.switch_worksheet(None);
    app.sync_trace_context();
    cad_plan_frame(&ctx, &mut app, vec![]);
    assert!(app.cad_ui.edit.is_none());
    app.trace.enabled = true;
    app.trace.reference = crate::trace::TraceReference::Worksheet(worksheet);
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    cad_plan_click(&ctx, &mut app, r.center());
    assert!(!app.cad_ui.canvas_selected);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn cad_canvas_explode_preview_cancel_and_atomic_confirmation_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, root, _) = cad_canvas_setup(language);
        cad_canvas_button(&ctx, &mut app, "Unlock");
        let before = serde_json::to_value(&app.host.document.editor.project).unwrap();
        let undo = app.host.document.editor.undo.len();
        cad_canvas_button(&ctx, &mut app, "Explode into Current View");
        for _ in 0..100 {
            cad_plan_frame(&ctx, &mut app, vec![]);
            if app
                .cad_ui
                .explode
                .as_ref()
                .is_some_and(|p| p.pending.is_none())
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            app.cad_ui.explode.as_ref().unwrap().prepared.is_some(),
            "{:?}",
            app.cad_ui.explode.as_ref().map(|r| &r.error)
        );
        assert!(
            app.cad_ui.palette_rect.is_none(),
            "review must not be obscured by the CAD palette"
        );
        let canvas = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
            .unwrap();
        cad_plan_click(&ctx, &mut app, canvas.right_bottom() - vec2(15., 15.));
        assert!(app.cad_ui.edit.is_none(), "review owns CAD editing input");
        assert_eq!(
            serde_json::to_value(&app.host.document.editor.project).unwrap(),
            before
        );
        cad_canvas_button(&ctx, &mut app, "Cancel");
        assert!(app.cad_ui.explode.is_none());
        assert_eq!(app.host.document.editor.undo.len(), undo);
        cad_canvas_button(&ctx, &mut app, "Explode into Current View");
        for _ in 0..100 {
            cad_plan_frame(&ctx, &mut app, vec![]);
            if app
                .cad_ui
                .explode
                .as_ref()
                .is_some_and(|p| p.pending.is_none())
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        cad_canvas_button(&ctx, &mut app, "I reviewed the conversion coverage");
        cad_canvas_button(&ctx, &mut app, "Explode");
        assert!(app.cad_ui.explode.is_none());
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .drawings
                .cad_underlays
                .len(),
            1,
            "keep original by default"
        );
        assert_eq!(app.host.document.editor.project.elements.len(), 2);
        let ids = app.host.document.editor.selection_ids();
        assert_eq!(ids.len(), 2);
        assert_eq!(
            app.host.document.editor.project.edit_state.groups,
            vec![ids.clone()]
        );
        app.host.document.editor.set_selection(vec![ids[0]]);
        assert_eq!(app.host.document.editor.selection_ids(), ids);
        assert_eq!(app.host.document.editor.undo.len(), undo + 1);
        app.dispatch_edit("Undo");
        assert_eq!(
            serde_json::to_value(&app.host.document.editor.project).unwrap(),
            before
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn cad_canvas_copy_preview_keeps_source_and_panel_motion_does_not_move_geometry() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    let original = app.host.document.editor.project.drawings.cad_underlays[0].clone();
    let before = serde_json::to_value(&app.host.document.editor.project).unwrap();
    cad_canvas_button(&ctx, &mut app, "Drag a Copy");
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    cad_plan_click(&ctx, &mut app, r.center());
    let out = cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::PointerMoved(r.center() + vec2(120., -60.))],
    );
    let candidate = app.cad_ui.edit.as_ref().unwrap().candidate.clone().unwrap();
    assert_ne!(candidate.id, original.id);
    for u in [&original, &candidate] {
        let expected = app.screen(r, u.transform.world([50000., 70000.]));
        assert!(
            paths(&out.shapes).iter().any(|p| p
                .points
                .first()
                .is_some_and(|p| p.distance(expected) < 0.01)),
            "both source and candidate must remain visible during copy preview"
        );
    }
    let panel = app.cad_ui.edit.as_ref().unwrap().panel.unwrap();
    cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(panel.center())]);
    assert_eq!(app.cad_ui.edit.as_ref().unwrap().candidate, Some(candidate));
    assert_eq!(
        serde_json::to_value(&app.host.document.editor.project).unwrap(),
        before
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cad_canvas_rotate_scale_numeric_move_and_view_guard_use_one_transaction() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    let undo = app.host.document.editor.undo.len();
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    let center = r.center();
    cad_canvas_button(&ctx, &mut app, "Rotate");
    cad_plan_click(&ctx, &mut app, center);
    cad_plan_click(&ctx, &mut app, center + vec2(60., 0.));
    cad_plan_click(&ctx, &mut app, center + vec2(0., -60.));
    let u = &app.host.document.editor.project.drawings.cad_underlays[0];
    assert!((u.transform.angle - 111.).abs() < 1e-7);
    assert!(u.transform.xy.distance(Point::new(7., 4.)) < 1e-7);
    assert_eq!(app.host.document.editor.undo.len(), undo + 1);
    cad_canvas_button(&ctx, &mut app, "Resize…");
    cad_canvas_button(&ctx, &mut app, "OK");
    cad_plan_click(&ctx, &mut app, center);
    cad_plan_click(&ctx, &mut app, center + vec2(60., 0.));
    cad_plan_click(&ctx, &mut app, center + vec2(120., 0.));
    let u = &app.host.document.editor.project.drawings.cad_underlays[0];
    assert!((u.transform.metres_per_unit - 0.002).abs() < 1e-12);
    assert!(u.transform.xy.distance(Point::new(8., 3.)) < 1e-7);
    assert_eq!(app.host.document.editor.undo.len(), undo + 2);
    app.host
        .document
        .editor
        .project
        .plan_options
        .dimension_style = DimensionStyle::PlainMeter;
    cad_canvas_button(&ctx, &mut app, "Drag");
    cad_plan_click(&ctx, &mut app, center);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::PointerMoved(center + vec2(60., 0.))],
    );
    cad_plan_frame(&ctx, &mut app, vec![Event::Text("2".into())]);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(app.cad_ui.edit.is_none());
    assert!(
        app.host.document.editor.project.drawings.cad_underlays[0]
            .transform
            .xy
            .distance(Point::new(10., 3.))
            < 1e-7
    );
    assert_eq!(app.host.document.editor.undo.len(), undo + 3);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    cad_canvas_button(&ctx, &mut app, "Drag");
    cad_plan_click(&ctx, &mut app, center);
    app.navigation.mode = viewport_navigation::Mode::Zoom;
    cad_plan_frame(&ctx, &mut app, vec![]);
    assert!(
        app.cad_ui.edit.is_some(),
        "navigation pauses the uncommitted CAD draft"
    );
    app.navigation.mode = viewport_navigation::Mode::Edit;
    app.host.document.editor.story = 1;
    cad_plan_frame(&ctx, &mut app, vec![]);
    assert!(
        app.cad_ui.edit.is_none(),
        "story changes invalidate the original placement context"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cad_canvas_space_pan_never_moves_or_commits_the_unlocked_drawing() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    let before = app
        .host
        .document
        .editor
        .project
        .drawings
        .cad_underlays
        .clone();
    let history = app.host.document.editor.undo.len();
    let center = app.plan_center;
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    let p = r.center();
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            Event::PointerMoved(p),
            Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
    );
    let end = p + vec2(100., 50.);
    cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(end)]);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::PointerButton {
            pos: end,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::Key {
            key: Key::Space,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_ne!(app.plan_center, center);
    assert!(app.cad_ui.edit.is_none());
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays,
        before
    );
    assert_eq!(app.host.document.editor.undo.len(), history);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cad_canvas_direct_drag_release_places_after_wheel_zoom_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, root, _) = cad_canvas_setup(language);
        cad_canvas_button(&ctx, &mut app, "Unlock");
        let r = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
            .unwrap();
        let start = r.center();
        let end = start + vec2(110., -60.);
        let original = app.host.document.editor.project.drawings.cad_underlays[0].clone();
        let undo = app.host.document.editor.undo.len();
        cad_plan_frame(
            &ctx,
            &mut app,
            vec![
                Event::PointerMoved(start),
                Event::PointerButton {
                    pos: start,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(end)]);
        assert!(
            app.cad_ui.edit.as_ref().is_some_and(|e| e.direct),
            "held drag starts CAD session"
        );
        cad_plan_frame(&ctx, &mut app, vec![]);
        let scale = app.plan_scale;
        cad_plan_frame(
            &ctx,
            &mut app,
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: vec2(0., 90.),
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(
            app.plan_scale > scale,
            "held CAD drag must allow wheel zoom"
        );
        assert_eq!(
            app.host.document.editor.project.drawings.cad_underlays[0],
            original
        );
        cad_plan_frame(
            &ctx,
            &mut app,
            vec![Event::PointerMoved(end + vec2(25., 10.))],
        );
        cad_plan_frame(
            &ctx,
            &mut app,
            vec![Event::PointerButton {
                pos: end + vec2(25., 10.),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(
            app.cad_ui.edit.is_none(),
            "release must place the CAD drawing"
        );
        assert_eq!(app.host.document.editor.undo.len(), undo + 1);
        let placed = app.host.document.editor.project.drawings.cad_underlays[0].clone();
        assert_ne!(placed.transform, original.transform);
        cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(start)]);
        assert_eq!(
            app.host.document.editor.project.drawings.cad_underlays[0],
            placed
        );
        app.dispatch_edit("Undo");
        assert_eq!(
            app.host.document.editor.project.drawings.cad_underlays[0],
            original
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn cad_canvas_georeferenced_move_can_confirm_and_undo_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, root, _) = cad_canvas_setup(language);
        cad_canvas_button(&ctx, &mut app, "Unlock");
        let shift = Point::new(500_000., 4_060_000.);
        app.plan_center.x += shift.x;
        app.plan_center.y += shift.y;
        let u = &mut app.host.document.editor.project.drawings.cad_underlays[0];
        u.transform.xy.x += shift.x;
        u.transform.xy.y += shift.y;
        let original = u.clone();
        cad_canvas_button(&ctx, &mut app, "Drag");
        let r = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
            .unwrap();
        cad_plan_click(&ctx, &mut app, r.center());
        cad_plan_click(&ctx, &mut app, r.center() + vec2(120., -60.));
        assert!(
            app.cad_ui.edit.is_none(),
            "survey coordinates must not be rejected as architectural geometry"
        );
        let u = &app.host.document.editor.project.drawings.cad_underlays[0];
        assert!((u.transform.xy.x - original.transform.xy.x - 2.).abs() < 1e-7);
        assert!((u.transform.xy.y - original.transform.xy.y - 1.).abs() < 1e-7);
        app.dispatch_edit("Undo");
        assert_eq!(
            app.host.document.editor.project.drawings.cad_underlays[0],
            original
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn cad_canvas_drag_near_viewport_edge_keeps_cursor_free_for_zoom_and_placement() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    cad_canvas_button(&ctx, &mut app, "Drag");
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    cad_plan_click(&ctx, &mut app, r.center());
    let pointer = r.right_bottom() - vec2(5., 8.);
    for _ in 0..4 {
        cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(pointer)]);
    }
    assert!(
        !app.cad_ui
            .edit
            .as_ref()
            .unwrap()
            .tracker
            .owns_pointer(pointer),
        "following readout must not cover the placement point at canvas edges"
    );
    let scale = app.plan_scale;
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            delta: vec2(0., 90.),
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        app.plan_scale > scale,
        "wheel zoom remains available at edge"
    );
    cad_plan_click(&ctx, &mut app, pointer);
    assert!(app.cad_ui.edit.is_none(), "edge click must place drawing");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cad_canvas_zoom_with_unsaved_work_and_live_recovery_keeps_draft_and_committed_snapshot() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    app.persist_trace_state(true);
    app.host.document.editor.mark_saved();
    app.initialize_recovery(&root.join("recovery"));
    cad_canvas_button(&ctx, &mut app, "Unlock");
    app.finish_recovery_write(true);
    let path = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
    let original = app.host.document.editor.project.drawings.cad_underlays[0].clone();
    let revision = app.host.document.editor.revision;
    let history = app.host.document.editor.undo.len();
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    cad_canvas_button(&ctx, &mut app, "Drag");
    cad_plan_click(&ctx, &mut app, r.center());
    let end = r.center() + vec2(100., -60.);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            Event::PointerMoved(end),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: vec2(0., 90.),
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let mut last = app.last_recovery_save;
    let mut writes = 0;
    for _ in 0..180 {
        cad_plan_frame(&ctx, &mut app, vec![]);
        if app.last_recovery_save != last {
            writes += 1;
            last = app.last_recovery_save;
        }
    }
    app.finish_recovery_write(true);
    assert!(
        app.cad_ui.edit.is_some(),
        "recovery after wheel zoom must not cancel a CAD draft"
    );
    assert_eq!(
        app.host.document.editor.revision, revision,
        "viewport motion is not a model/settings revision"
    );
    assert_eq!(
        writes, 1,
        "one settled wheel stream writes its latest confirmed viewport once"
    );
    let recovered = storage::load(&path).unwrap();
    assert_eq!(
        recovered.drawings.cad_underlays[0], original,
        "unconfirmed CAD preview must not enter recovery"
    );
    assert_eq!(recovered.trace.viewport.unwrap().scale, app.plan_scale);
    cad_plan_click(&ctx, &mut app, end);
    assert!(
        app.cad_ui.edit.is_none(),
        "placement remains confirmable after zoom settles"
    );
    assert_eq!(app.host.document.editor.undo.len(), history + 1);
    app.finish_recovery_write(true);
    assert_eq!(
        storage::load(&path).unwrap().drawings.cad_underlays,
        app.host.document.editor.project.drawings.cad_underlays
    );
    app.dispatch_edit("Undo");
    cad_plan_frame(&ctx, &mut app, vec![]);
    app.finish_recovery_write(true);
    assert_eq!(
        storage::load(&path).unwrap().drawings.cad_underlays[0],
        original
    );
    app.recovery_slot = None;
    std::fs::remove_dir_all(root).unwrap();
}

fn cad_frame_test_edge(ctx: &Context, app: &AtelierApp) -> Pos2 {
    let rect = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    let u = &app.host.document.editor.project.drawings.cad_underlays[0];
    let b = app.host.document.editor.project.drawings.cad_sources[0]
        .report
        .bounds
        .unwrap();
    app.screen(rect, u.transform.world([b[2], (b[1] + b[3]) / 2.]))
}
fn cad_frame_test_key(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}
#[test]
fn cad_frame_second_edge_click_numeric_offset_uses_shared_palette_and_one_undo() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, root, _) = cad_canvas_setup(language);
        cad_canvas_button(&ctx, &mut app, "Unlock");
        app.host
            .document
            .editor
            .project
            .plan_options
            .dimension_style = DimensionStyle::PlainMillimeter;
        let before = app.host.document.editor.project.drawings.cad_underlays[0].clone();
        let undo = app.host.document.editor.undo.len();
        let original = app.cad_frame_source_frame(&before).unwrap();
        let edge = cad_frame_test_edge(&ctx, &app);
        cad_plan_click(&ctx, &mut app, edge);
        assert!(app.cad_ui.frame_edit.is_some());
        assert!(app.cad_ui.edit.is_none());
        let delta = before.transform.angle.to_radians();
        let target = edge + vec2((delta.cos() * 20.) as f32, (-delta.sin() * 20.) as f32);
        cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(target)]);
        let palette = app.cad_ui.frame_edit.as_ref().unwrap().palette.unwrap();
        assert!(palette.width() > 0.);
        assert!(
            ctx.data(
                |d| d.get_temp::<Rect>(Id::new(("wall_pet", WallPetCommand::OffsetEdge as u8)))
            )
            .is_some()
        );
        assert_eq!(
            app.host.document.editor.project.drawings.cad_underlays[0],
            before
        );
        cad_plan_frame(&ctx, &mut app, vec![cad_frame_test_key(Key::D)]);
        cad_plan_frame(&ctx, &mut app, vec![Event::Text("50".into())]);
        cad_plan_frame(&ctx, &mut app, vec![cad_frame_test_key(Key::Enter)]);
        assert!(
            app.cad_ui.frame_edit.is_none(),
            "{}",
            app.host.document.editor.status
        );
        let after = &app.host.document.editor.project.drawings.cad_underlays[0];
        assert_eq!(after.transform, before.transform);
        let frame = after.frame.as_ref().unwrap();
        assert!((frame.points[1].x - original.points[1].x - 50.).abs() < 1e-6);
        assert!((frame.points[2].x - original.points[2].x - 50.).abs() < 1e-6);
        assert_eq!(frame.points[0], original.points[0]);
        assert_eq!(frame.points[3], original.points[3]);
        assert_eq!(app.host.document.editor.undo.len(), undo + 1);
        app.dispatch_edit("Undo");
        assert_eq!(
            app.host.document.editor.project.drawings.cad_underlays[0],
            before
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn cad_frame_rectangle_entry_cancel_invalid_and_restore_use_same_transaction() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    let before = app.host.document.editor.project.drawings.cad_underlays[0].clone();
    let history = app.host.document.editor.undo.len();
    cad_canvas_button(&ctx, &mut app, "Crop with rectangle");
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    let first = r.center() + vec2(-30., 30.);
    cad_plan_click(&ctx, &mut app, first);
    cad_plan_click(&ctx, &mut app, first);
    assert!(app.cad_ui.frame_edit.is_some());
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0],
        before
    );
    cad_plan_frame(&ctx, &mut app, vec![cad_frame_test_key(Key::Escape)]);
    assert!(app.cad_ui.frame_edit.is_none());
    assert_eq!(app.host.document.editor.undo.len(), history);
    cad_canvas_button(&ctx, &mut app, "Crop with rectangle");
    cad_plan_click(&ctx, &mut app, first);
    cad_plan_click(&ctx, &mut app, r.center() + vec2(100., -50.));
    assert!(app.cad_ui.frame_edit.is_none());
    assert!(
        app.host.document.editor.project.drawings.cad_underlays[0]
            .frame
            .is_some()
    );
    assert_eq!(app.host.document.editor.undo.len(), history + 1);
    cad_canvas_button(&ctx, &mut app, "Restore full drawing");
    assert!(
        app.host.document.editor.project.drawings.cad_underlays[0]
            .frame
            .is_none()
    );
    assert_eq!(app.host.document.editor.undo.len(), history + 2);
    app.dispatch_edit("Undo");
    assert!(
        app.host.document.editor.project.drawings.cad_underlays[0]
            .frame
            .is_some()
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn cad_frame_preview_wheel_and_navigation_keep_recovery_on_committed_geometry() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    app.persist_trace_state(true);
    app.host.document.editor.mark_saved();
    app.initialize_recovery(&root.join("frame-recovery"));
    cad_canvas_button(&ctx, &mut app, "Unlock");
    app.finish_recovery_write(true);
    let path = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
    let before = app.host.document.editor.project.drawings.cad_underlays[0].clone();
    let history = app.host.document.editor.undo.len();
    let revision = app.host.document.editor.revision;
    let edge = cad_frame_test_edge(&ctx, &app);
    cad_plan_click(&ctx, &mut app, edge);
    for i in 0..12 {
        cad_plan_frame(
            &ctx,
            &mut app,
            vec![
                Event::PointerMoved(edge + vec2(18. + i as f32, 0.)),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Move,
                    delta: vec2(0., 3.),
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    assert!(app.cad_ui.frame_edit.as_ref().unwrap().candidate.is_some());
    let mut last = app.last_recovery_save;
    let mut writes = 0;
    for _ in 0..180 {
        cad_plan_frame(&ctx, &mut app, vec![]);
        if app.last_recovery_save != last {
            writes += 1;
            last = app.last_recovery_save;
        }
    }
    app.finish_recovery_write(true);
    assert!(
        writes <= 1,
        "viewport stream must settle once, got {writes}"
    );
    assert_eq!(app.host.document.editor.revision, revision);
    assert_eq!(app.host.document.editor.undo.len(), history);
    assert_eq!(
        storage::load(&path).unwrap().drawings.cad_underlays[0],
        before
    );
    let pointer = edge + vec2(45., -10.);
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            cad_frame_test_key(Key::Space),
            Event::PointerButton {
                pos: pointer,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![Event::PointerMoved(pointer + vec2(35., 10.))],
    );
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: pointer + vec2(35., 10.),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert!(app.cad_ui.frame_edit.is_some());
    assert_eq!(app.host.document.editor.undo.len(), history);
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0],
        before
    );
    cad_plan_frame(
        &ctx,
        &mut app,
        vec![
            Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            cad_frame_test_key(Key::Escape),
        ],
    );
    assert!(app.cad_ui.frame_edit.is_none());
    assert_eq!(app.host.document.editor.revision, revision);
    // The final navigation/Escape frames can schedule a background write.
    // Join it before removing its temporary directory; keep recovery assertions intact.
    app.finish_recovery_write(true);
    app.recovery_slot = None;
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cad_frame_selected_boundary_has_priority_over_overlapping_native_line() {
    let (ctx, mut app, root, worksheet) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    let underlay = app.host.document.editor.project.drawings.cad_underlays[0].clone();
    let bounds = app.host.document.editor.project.drawings.cad_sources[0]
        .report
        .bounds
        .unwrap();
    let a = underlay.transform.world([bounds[2], bounds[1]]);
    let b = underlay.transform.world([bounds[2], bounds[3]]);
    let element = app.host.document.editor.creation_candidate(
        Material::Concrete,
        Default::default(),
        Shape::Polyline {
            points: vec![a, b],
            arcs: vec![],
        },
    );
    app.host
        .document
        .editor
        .apply(crate::command::ModelCommand::AddElement { element })
        .unwrap();
    assert_eq!(
        app.host.document.editor.project.elements[0].worksheet,
        Some(worksheet)
    );
    let edge = cad_frame_test_edge(&ctx, &app);
    let r = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    assert!(
        geometry::hit_plan(
            &app.host.document.editor.project,
            app.host.document.editor.story,
            app.world(r, edge),
            6. / app.plan_scale
        )
        .is_some()
    );
    let history = app.host.document.editor.undo.len();
    cad_plan_click(&ctx, &mut app, edge);
    assert!(app.cad_ui.frame_edit.is_some());
    assert_eq!(app.host.document.editor.undo.len(), history);
    assert!(app.host.document.editor.selection_ids().is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cad_frame_polygon_nodes_backspace_and_close_commit_once() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    let original = app.host.document.editor.project.drawings.cad_underlays[0].clone();
    let history = app.host.document.editor.undo.len();
    cad_canvas_button(&ctx, &mut app, "Crop with polygon");
    let rect = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("cad_test_canvas")))
        .unwrap();
    let points = [
        rect.center() + vec2(-50., 20.),
        rect.center() + vec2(80., 20.),
        rect.center() + vec2(80., -60.),
        rect.center() + vec2(-50., -60.),
    ];
    for point in points {
        cad_plan_click(&ctx, &mut app, point);
    }
    assert_eq!(
        app.cad_ui
            .frame_edit
            .as_ref()
            .unwrap()
            .points
            .points()
            .len(),
        4
    );
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0],
        original
    );
    cad_plan_frame(&ctx, &mut app, vec![cad_frame_test_key(Key::Backspace)]);
    assert_eq!(
        app.cad_ui
            .frame_edit
            .as_ref()
            .unwrap()
            .points
            .points()
            .len(),
        3
    );
    assert_eq!(app.host.document.editor.undo.len(), history);
    cad_plan_click(&ctx, &mut app, points[3]);
    assert_eq!(
        app.cad_ui
            .frame_edit
            .as_ref()
            .unwrap()
            .points
            .points()
            .len(),
        4
    );
    cad_plan_click(&ctx, &mut app, points[0]);
    assert!(
        app.cad_ui.frame_edit.is_none(),
        "{}",
        app.host.document.editor.status
    );
    let frame = app.host.document.editor.project.drawings.cad_underlays[0]
        .frame
        .as_ref()
        .unwrap();
    assert_eq!(frame.points.len(), 5);
    assert_eq!(frame.points.first(), frame.points.last());
    assert!(frame.arcs.is_empty());
    assert!(frame.validate().is_ok());
    assert_eq!(app.host.document.editor.undo.len(), history + 1);
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0].transform,
        original.transform
    );
    app.dispatch_edit("Undo");
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0],
        original
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cad_frame_real_curve_pet_button_previews_exact_arc_and_confirms_undoably() {
    let (ctx, mut app, root, _) = cad_canvas_setup(UiLanguage::English);
    cad_canvas_button(&ctx, &mut app, "Unlock");
    let original = app.host.document.editor.project.drawings.cad_underlays[0].clone();
    let history = app.host.document.editor.undo.len();
    let edge = cad_frame_test_edge(&ctx, &app);
    cad_plan_click(&ctx, &mut app, edge);
    for _ in 0..3 {
        cad_plan_frame(&ctx, &mut app, vec![]);
    }
    let curve = ctx
        .data(|d| d.get_temp::<Rect>(Id::new(("wall_pet", WallPetCommand::Curve as u8))))
        .unwrap();
    cad_plan_click(&ctx, &mut app, curve.center());
    assert_eq!(
        app.cad_ui.frame_edit.as_ref().unwrap().mode,
        CadFrameMode::Contour(WallPetCommand::Curve)
    );
    let angle = original.transform.angle.to_radians();
    let target = edge + vec2((angle.cos() * 28.) as f32, (-angle.sin() * 28.) as f32);
    cad_plan_frame(&ctx, &mut app, vec![Event::PointerMoved(target)]);
    let candidate = app
        .cad_ui
        .frame_edit
        .as_ref()
        .unwrap()
        .candidate
        .as_ref()
        .unwrap();
    let frame = candidate.frame.as_ref().unwrap();
    assert!(frame.arcs[1].is_some());
    assert!(matches!(
        frame.geometry().unwrap().segments[1],
        crate::polyline_geometry::CurveSegment::Arc { .. }
    ));
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0],
        original
    );
    assert_eq!(app.host.document.editor.undo.len(), history);
    cad_plan_click(&ctx, &mut app, target);
    assert!(
        app.cad_ui.frame_edit.is_none(),
        "{}",
        app.host.document.editor.status
    );
    assert!(
        app.host.document.editor.project.drawings.cad_underlays[0]
            .frame
            .as_ref()
            .unwrap()
            .arcs[1]
            .is_some()
    );
    assert_eq!(app.host.document.editor.undo.len(), history + 1);
    app.dispatch_edit("Undo");
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0],
        original
    );
    std::fs::remove_dir_all(root).unwrap();
}

use super::*;

#[test]
fn cad_resize_preview_and_commit_keep_the_native_crop_contour() {
    let (_, mut app, root) = fixture(UiLanguage::English);
    let path = root.join("cropped.dxf");
    std::fs::write(&path, "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n4000000\n20\n5000000\n11\n4000100\n21\n5000100\n0\nENDSEC\n0\nEOF\n").unwrap();
    let source = crate::cad_reference::prepare(&path, None, &root.join("cad-cache")).unwrap();
    let (mut drawings, worksheet, _) = crate::cad_reference::attach(
        &app.host.document.editor.project.drawings,
        source,
        None,
        crate::cad_reference::Transform {
            anchor: [4000000., 5000000.],
            xy: Point::new(40., 60.),
            angle: 37.,
            metres_per_unit: 0.01,
            ..Default::default()
        },
        true,
    )
    .unwrap();
    let contour = crate::cad_frame::CadFrame {
        points: vec![
            Point::new(4000010., 5000010.),
            Point::new(4000040., 5000010.),
            Point::new(4000040., 5000020.),
            Point::new(4000020., 5000020.),
            Point::new(4000020., 5000040.),
            Point::new(4000010., 5000040.),
            Point::new(4000010., 5000010.),
        ],
        arcs: vec![],
    };
    drawings.cad_underlays[0].frame = Some(contour.clone());
    let original = drawings.cad_underlays[0].clone();
    app.host.document.editor.project.drawings = drawings;
    app.host
        .document
        .editor
        .project
        .plan_options
        .active_worksheet = Some(worksheet);
    let before = app.host.document.editor.project.clone();
    let origin = Point::new(10., 15.);
    let outline = app
        .resize_target_outline(&ResizeTarget::Cad(original.clone()), origin, 2.)
        .unwrap();
    assert_eq!(outline.len(), contour.points.len());
    for (point, native) in outline.iter().zip(&contour.points) {
        let world = original.transform.world([native.x, native.y]);
        assert!(
            point.distance(Point::new(
                origin.x + (world.x - origin.x) * 2.,
                origin.y + (world.y - origin.y) * 2.
            )) < 1e-8
        );
    }
    assert_eq!(app.host.document.editor.project, before);
    app.commit_resize_target(ResizeTarget::Cad(original), origin, 2.)
        .unwrap();
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[0].frame,
        Some(contour)
    );
    assert_eq!(app.host.document.editor.undo.len(), 1);
    app.host.document.editor.undo();
    assert_eq!(app.host.document.editor.project, before);
    std::fs::remove_dir_all(root).unwrap();
}

fn frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) {
    let time = ctx.input(|i| i.time) + 0.05;
    let mut output = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 760.))),
            focused: true,
            time: Some(time),
            events,
            ..Default::default()
        },
        |ui| {
            app.shortcuts(ctx);
            egui::CentralPanel::default().show(ui, |ui| {
                ctx.data_mut(|data| {
                    data.insert_temp(
                        Id::new("resize_test_canvas"),
                        ui.available_rect_before_wrap(),
                    )
                });
                if app.view == View::Model {
                    app.model_view(ui);
                } else {
                    app.plan(ui);
                }
            });
            app.reshape_dialog(ctx);
            app.autosave_recovery(ctx);
        },
    );
    output.textures_delta.clear();
}
fn click(ctx: &Context, app: &mut AtelierApp, pos: Pos2) {
    frame(ctx, app, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }],
        );
    }
}
fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}
fn fixture(lang: UiLanguage) -> (Context, AtelierApp, PathBuf) {
    let ctx = Context::default();
    AtelierApp::style(&ctx);
    let mut app = AtelierApp::from_renderer(None, "Resize targets".into());
    app.recovery_slot = None;
    app.view = View::Plan;
    app.trace.enabled = false;
    app.language = lang;
    app.plan_center = Point::default();
    app.plan_scale = 25.;
    let root = std::env::temp_dir().join(format!(
        "oa-resize-target-{}",
        storage::new_document_identity()
    ));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("image.png");
    image::RgbaImage::from_pixel(400, 200, image::Rgba([80, 120, 160, 255]))
        .save(&path)
        .unwrap();
    let mut page = crate::drawings::import(&path, &root.join("cache"), 1).unwrap();
    page.placement = Some(crate::drawings::DrawingPlacement {
        worksheet: None,
        story: 0,
        origin: Point::new(-2., 1.),
        angle: 0.,
        visible: true,
        opacity: 255,
        frame: None,
    });
    let mut project = Project::default();
    project.drawings.pages.push(page);
    project
        .drawings
        .add_region(1, 0, [0., 0., 400., 200.])
        .unwrap();
    app.host.document.editor = Editor::new(project);
    app.host.document.editor.set_tool(Tool::Select);
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    (ctx, app, root)
}
fn start(ctx: &Context, app: &mut AtelierApp) -> Rect {
    let rect = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("resize_test_canvas")))
        .unwrap();
    click(ctx, app, rect.center());
    assert!(app.drawings_ui.canvas_selected);
    frame(
        ctx,
        app,
        vec![key(Key::K, Modifiers::COMMAND | Modifiers::MAC_CMD)],
    );
    assert!(
        app.reshape_session
            .as_ref()
            .is_some_and(|s| s.target.is_some()),
        "resize did not start: {} enabled={}",
        app.host.document.editor.status,
        app.edit_command_enabled("Resize…")
    );
    frame(
        ctx,
        app,
        vec![Event::Key {
            key: Key::K,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    for _ in 0..3 {
        frame(ctx, app, vec![Event::ModifiersChanged(Modifiers::NONE)]);
    }
    let ok = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("reshape_ok")))
        .unwrap();
    click(ctx, app, ok.center());
    assert!(!app.reshape_session.as_ref().unwrap().dialog);
    rect
}

#[test]
fn personal_resize_key_uses_canvas_image_selection_without_model_elements_bilingual() {
    use crate::workbench::shortcuts::{self, Chord};
    for lang in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, root) = fixture(lang);
        app.initialize_work_mode(&root);
        let mut config = app.host.environment.as_ref().unwrap().configuration.clone();
        let mut profile = config.resolve(&config.active).unwrap();
        shortcuts::assign(
            &mut profile.shortcuts,
            "edit.resize",
            Some(vec![Chord::new("F8", false, false, false)]),
        )
        .unwrap();
        config.put(profile.layer());
        app.host.environment.as_mut().unwrap().save(config).unwrap();
        let rect = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("resize_test_canvas")))
            .unwrap();
        click(&ctx, &mut app, rect.center());
        assert!(app.drawings_ui.canvas_selected);
        assert!(app.host.document.editor.selection_ids().is_empty());
        let before = app.host.document.editor.project.clone();
        frame(&ctx, &mut app, vec![key(Key::F8, Modifiers::NONE)]);
        assert!(
            app.reshape_session
                .as_ref()
                .is_some_and(|s| s.dialog && s.target.is_some()),
            "{}",
            app.host.document.editor.status
        );
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.host.document.editor.undo.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn image_cmd_k_three_points_preview_cancel_commit_and_history_bilingual() {
    for lang in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, root) = fixture(lang);
        let before = app.host.document.editor.project.clone();
        let rect = start(&ctx, &mut app);
        click(&ctx, &mut app, rect.center());
        click(&ctx, &mut app, rect.center() + vec2(50., 0.));
        frame(
            &ctx,
            &mut app,
            vec![Event::PointerMoved(rect.center() + vec2(100., 0.))],
        );
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.host.document.editor.undo.is_empty());
        assert!(app.reshape_session.as_ref().unwrap().reference.is_some());
        frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        frame(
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
        assert!(app.reshape_session.is_none());
        assert_eq!(app.host.document.editor.project, before);
        let rect = start(&ctx, &mut app);
        click(&ctx, &mut app, rect.center());
        click(&ctx, &mut app, rect.center() + vec2(50., 0.));
        click(&ctx, &mut app, rect.center() + vec2(100., 0.));
        assert!(app.reshape_session.is_none());
        let page = &app.host.document.editor.project.drawings.pages[0];
        assert_eq!(page.size_m(0.01), [8., 4.]);
        assert_eq!(page.placement.as_ref().unwrap().origin, Point::new(-4., 2.));
        assert_eq!(page.sha256, before.drawings.pages[0].sha256);
        assert_eq!(app.host.document.editor.undo.len(), 1);
        let after = app.host.document.editor.project.clone();
        app.dispatch_edit("Undo");
        assert_eq!(app.host.document.editor.project, before);
        app.dispatch_edit("Redo");
        assert_eq!(app.host.document.editor.project, after);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn image_cmd_k_navigation_and_live_recovery_never_commit_a_draft() {
    let (ctx, mut app, root) = fixture(UiLanguage::English);
    app.host.document.editor.project.name = "Unsaved image project".into();
    app.initialize_recovery(&root.join("recovery"));
    frame(&ctx, &mut app, vec![]);
    app.finish_recovery_write(true);
    let snapshot = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
    let recovered_before = storage::load(&snapshot).unwrap().drawings;
    let rect = start(&ctx, &mut app);
    click(&ctx, &mut app, rect.center());
    click(&ctx, &mut app, rect.center() + vec2(50., 0.));
    let revision = app.host.document.editor.revision;
    let original = app.host.document.editor.project.drawings.clone();
    frame(
        &ctx,
        &mut app,
        vec![
            Event::PointerMoved(rect.center() + vec2(100., 0.)),
            Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., 50.),
                modifiers: Modifiers::NONE,
            },
        ],
    );
    for _ in 0..20 {
        frame(&ctx, &mut app, vec![]);
    }
    app.finish_recovery_write(true);
    assert_eq!(app.host.document.editor.revision, revision);
    assert_eq!(app.host.document.editor.project.drawings, original);
    assert_eq!(storage::load(&snapshot).unwrap().drawings, recovered_before);
    assert!(app.reshape_session.is_some());
    // A Space-owned primary gesture and its release may never be the third point.
    frame(
        &ctx,
        &mut app,
        vec![
            key(Key::Space, Modifiers::NONE),
            Event::PointerButton {
                pos: rect.center(),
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
            Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: rect.center(),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert!(app.reshape_session.is_some());
    assert_eq!(app.host.document.editor.project.drawings, original);
    frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
    app.recovery_slot = None;
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn model_cmd_k_uses_same_dialog_vectors_command_and_undo() {
    let (ctx, mut app, root) = fixture(UiLanguage::English);
    let id = app.host.document.editor.project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::default(),
            end: Point::new(2., 0.),
            thickness: 0.2,
            height: 3.,
        },
    );
    app.host.document.editor.set_selection(vec![id]);
    app.view = View::Model;
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    let before = app.host.document.editor.project.clone();
    frame(
        &ctx,
        &mut app,
        vec![key(Key::K, Modifiers::COMMAND | Modifiers::MAC_CMD)],
    );
    assert!(app.reshape_session.as_ref().unwrap().target.is_none());
    for _ in 0..3 {
        frame(
            &ctx,
            &mut app,
            vec![Event::ModifiersChanged(Modifiers::NONE)],
        );
    }
    let ok = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("reshape_ok")))
        .unwrap();
    click(&ctx, &mut app, ok.center());
    let rect = ctx
        .data(|d| d.get_temp::<Rect>(Id::new("resize_test_canvas")))
        .unwrap();
    let screen = |app: &AtelierApp, x: f64| {
        let p = app
            .camera
            .matrix(rect.aspect_ratio().into())
            .project_point3(glam::DVec3::new(x, 0., 0.));
        pos2(
            f64::from(rect.left()) + (p.x + 1.) * f64::from(rect.width()) * 0.5,
            f64::from(rect.top()) + (1. - p.y) * f64::from(rect.height()) * 0.5,
        )
    };
    for x in [0., 1.] {
        let p = screen(&app, x);
        click(&ctx, &mut app, p);
    }
    assert_eq!(app.host.document.editor.project, before);
    assert_eq!(
        app.reshape_session.as_ref().unwrap().model_space,
        Some(true)
    );
    let p = screen(&app, 2.);
    click(&ctx, &mut app, p);
    assert!(app.reshape_session.is_none());
    let Shape::Wall { end, .. } = app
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
        panic!()
    };
    assert!((end.x - 4.).abs() < 1e-5);
    assert_eq!(app.host.document.editor.undo.len(), 1);
    app.host.document.editor.undo();
    assert_eq!(app.host.document.editor.project, before);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn numeric_image_preview_uses_two_axes_and_never_changes_authoritative_project() {
    let (_, mut app, root) = fixture(UiLanguage::English);
    let before = app.host.document.editor.project.clone();
    app.drawings_ui.settings = true;
    app.drawings_ui.placement_draft =
        Some((1, before.drawings.pages[0].placement.clone().unwrap()));
    app.drawings_ui.placement_base_revision = Some(app.host.document.editor.revision);
    app.drawings_ui.size_mm = 8000.;
    app.drawings_ui.size_height_mm = 3000.;
    app.drawings_ui.resize_anchor = [1, 1];
    let preview = app.numeric_image_resize_preview().unwrap();
    assert_eq!(preview.size_m(0.01), [8., 3.]);
    assert_eq!(
        preview.world([200., 100.], 0.01),
        before.drawings.pages[0].world([200., 100.], 0.01)
    );
    assert_eq!(app.host.document.editor.project, before);
    app.drawings_ui.size_height_mm = 0.;
    assert!(app.numeric_image_resize_preview().is_none());
    assert_eq!(app.host.document.editor.project, before);
    std::fs::remove_dir_all(root).unwrap();
}

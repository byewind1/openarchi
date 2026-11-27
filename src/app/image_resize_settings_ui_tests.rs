use super::*;

fn fixture(language: UiLanguage) -> (Context, AtelierApp, PathBuf) {
    let ctx = Context::default();
    AtelierApp::style(&ctx);
    let mut app = AtelierApp::from_renderer(None, "Image settings test".into());
    app.recovery_slot = None;
    app.language = language;
    let root = std::env::temp_dir().join(format!(
        "oa-image-settings-{}",
        storage::new_document_identity()
    ));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("source.png");
    image::RgbaImage::from_pixel(400, 200, image::Rgba([80, 120, 160, 255]))
        .save(&source)
        .unwrap();
    let mut page = drawings::import(&source, &root.join("cache"), 1).unwrap();
    page.placement = Some(DrawingPlacement {
        worksheet: None,
        story: 0,
        origin: Point::new(4., 8.),
        angle: 30.,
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
    app.select_drawing(1);
    (ctx, app, root)
}

fn frame(ctx: &Context, app: &mut AtelierApp, events: Vec<egui::Event>) {
    let time = ctx.input(|i| i.time) + 0.05;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 1200.))),
            time: Some(time),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| app.drawing_placement_settings(ui, 1),
    );
    output.textures_delta.clear();
}
fn click(ctx: &Context, app: &mut AtelierApp, name: &str) {
    let pos = app.drawings_ui.rects[name].center();
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}
fn enter(ctx: &Context, app: &mut AtelierApp, name: &str, value: &str) {
    click(ctx, app, name);
    click(ctx, app, name);
    frame(
        ctx,
        app,
        vec![
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers {
                    command: true,
                    mac_cmd: true,
                    ..Default::default()
                },
            },
            egui::Event::Text(value.into()),
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    frame(ctx, app, vec![]);
}

#[test]
fn image_settings_width_height_lock_anchor_cancel_and_shared_history_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, root) = fixture(language);
        frame(&ctx, &mut app, vec![]);
        assert!(!app.drawings_ui.free_size);
        assert_eq!(app.drawings_ui.resize_anchor, [1, 1]);
        let initial = app.host.document.editor.project.clone();
        let center = initial.drawings.pages[0].world([200., 100.], 0.01);
        enter(&ctx, &mut app, "Drawing width (mm)", "8000");
        assert_eq!(app.drawings_ui.size_mm, 8000.);
        assert_eq!(app.drawings_ui.size_height_mm, 4000.);
        assert_eq!(app.host.document.editor.project, initial);
        click(&ctx, &mut app, "Cancel");
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.drawings_ui.size_mm, 4000.);
        assert_eq!(app.host.document.editor.project, initial);
        enter(&ctx, &mut app, "Drawing height (mm)", "3000");
        assert_eq!(app.drawings_ui.size_mm, 6000.);
        assert_eq!(app.drawings_ui.size_height_mm, 3000.);
        click(&ctx, &mut app, "Keep proportions");
        enter(&ctx, &mut app, "Drawing width (mm)", "9000");
        assert_eq!(app.drawings_ui.size_mm, 9000.);
        assert_eq!(app.drawings_ui.size_height_mm, 3000.);
        assert_eq!(app.host.document.editor.project, initial);
        click(&ctx, &mut app, "Apply drawing placement");
        let accepted = app.host.document.editor.project.clone();
        assert_eq!(accepted.drawings.pages[0].size_m(0.01), [9., 3.]);
        assert!(
            accepted.drawings.pages[0]
                .world([200., 100.], 0.01)
                .distance(center)
                < 1e-10
        );
        app.host.document.editor.undo();
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.host.document.editor.project, initial);
        assert_eq!(
            [app.drawings_ui.size_mm, app.drawings_ui.size_height_mm],
            [4000., 2000.]
        );
        app.host.document.editor.redo();
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.host.document.editor.project, accepted);
        assert_eq!(
            [app.drawings_ui.size_mm, app.drawings_ui.size_height_mm],
            [9000., 3000.]
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn image_settings_illegal_or_stale_draft_never_changes_project() {
    let (ctx, mut app, root) = fixture(UiLanguage::English);
    frame(&ctx, &mut app, vec![]);
    let initial = app.host.document.editor.project.clone();
    app.drawings_ui.size_mm = 0.;
    assert!(app.apply_image_placement_settings(1).is_err());
    assert_eq!(app.host.document.editor.project, initial);
    app.drawings_ui.size_mm = 8000.;
    app.host.document.editor.project.drawings.pages[0]
        .placement
        .as_mut()
        .unwrap()
        .origin
        .x += 1.;
    app.host.document.editor.revision += 1;
    let changed = app.host.document.editor.project.clone();
    assert!(app.apply_image_placement_settings(1).is_err());
    assert_eq!(app.host.document.editor.project, changed);
    frame(&ctx, &mut app, vec![]);
    assert_eq!(
        app.drawings_ui.placement_draft.as_ref().unwrap().1.origin.x,
        5.
    );
    assert_eq!(app.drawings_ui.size_mm, 4000.);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn image_display_consumers_use_independent_source_axes_and_crop_after_rotation() {
    let (_ctx, mut app, root) = fixture(UiLanguage::English);
    let page = &mut app.host.document.editor.project.drawings.pages[0];
    page.display_scale = [2., 0.5];
    page.placement.as_mut().unwrap().frame = Some([40., 20., 300., 180.]);
    let page = page.clone();
    let pixels = [[40., 20.], [300., 20.], [300., 180.], [40., 180.]];
    let corners = app.drawing_frame_points(1, false);
    for (pixel, corner) in pixels.into_iter().zip(corners) {
        let expected = page.world(pixel, 0.01);
        assert!(app.source_world(1, pixel).distance(expected) < 1e-10);
        assert!(corner.distance(expected) < 1e-10);
        let restored = app.source_pixel(1, corner);
        assert!((restored[0] - pixel[0]).abs() < 1e-9);
        assert!((restored[1] - pixel[1]).abs() < 1e-9);
    }
    assert_eq!(page.size_m(0.01), [8., 1.]);
    std::fs::remove_dir_all(root).unwrap();
}

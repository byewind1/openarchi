use super::*;
use crate::drafting::{DraftingGeometry, DraftingSpec, DraftingStyle};

fn text_spec(text: &str) -> DraftingSpec {
    DraftingSpec {
        geometry: DraftingGeometry::Text {
            position: Point::new(1., 2.),
            text: text.into(),
            height: 0.6,
            angle_degrees: 45.,
            width_factor: 1.5,
        },
        style: DraftingStyle::default(),
        source_identity: None,
    }
}
fn setup(spec: DraftingSpec) -> (Context, AtelierApp, u64) {
    let ctx = Context::default();
    ctx.enable_accesskit();
    AtelierApp::style(&ctx);
    let mut app = AtelierApp::from_renderer(None, "Drafting UI test".into());
    app.recovery_slot = None;
    app.language = UiLanguage::English;
    let mut project = Project::default();
    let id = project.add(0, Material::Plaster, Shape::Drafting { spec });
    app.host.document.editor = Editor::new(project);
    app.plan_scale = 30.;
    app.plan_center = Point::new(4., 4.);
    (ctx, app, id)
}
fn frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) -> FullOutput {
    let mut out = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 900.))),
            events,
            focused: true,
            ..Default::default()
        },
        |ui| {
            app.shortcuts(ctx);
            egui::CentralPanel::default().show(ui, |ui| app.plan(ui));
            app.element_settings_dialog(ctx);
        },
    );
    out.textures_delta.clear();
    out
}

#[test]
fn drafting_option_pickup_activates_real_creation_and_never_copies_source_outline() {
    let geometries = [
        text_spec("Picked text").geometry,
        DraftingGeometry::Point {
            position: Point::new(1., 2.),
        },
        DraftingGeometry::Path {
            points: vec![Point::new(1., 2.), Point::new(3., 2.)],
            arcs: Vec::new(),
        },
        DraftingGeometry::Fill {
            rings: vec![vec![
                Point::new(1., 2.),
                Point::new(3., 2.),
                Point::new(3., 4.),
                Point::new(1., 4.),
            ]],
        },
    ];
    for geometry in geometries {
        let spec = DraftingSpec {
            geometry,
            style: DraftingStyle {
                line_rgb: [101, 31, 151],
                line_width_mm: 0.72,
                fill_rgb: Some([211, 151, 71]),
            },
            source_identity: Some("DXF:source-record".into()),
        };
        let (ctx, mut app, id) = setup(spec.clone());
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        let original = app.host.document.editor.project.elements[0].clone();
        let rect = Rect::from_min_max(pos2(8., 8.), pos2(992., 892.));
        let at = app.screen(rect, Point::new(1., 2.));
        let modifiers = Modifiers {
            alt: true,
            ..Default::default()
        };
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut app,
                vec![
                    Event::ModifiersChanged(modifiers),
                    Event::PointerMoved(at),
                    Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ],
            );
        }
        frame(
            &ctx,
            &mut app,
            vec![Event::ModifiersChanged(Modifiers::NONE)],
        );
        assert!(
            app.drafting_ui.active.is_some(),
            "actual Option gesture must activate drafting creation"
        );
        assert_eq!(app.host.document.editor.tool, Tool::Select);
        assert_eq!(app.host.document.editor.project.elements[0], original);
        assert!(app.host.document.editor.undo.is_empty());
        let point = Point::new(6., 6.);
        click_world(&ctx, &mut app, rect, point);
        if matches!(
            spec.geometry,
            DraftingGeometry::Path { .. } | DraftingGeometry::Fill { .. }
        ) {
            assert_eq!(app.host.document.editor.project.elements.len(), 1);
            click_world(&ctx, &mut app, rect, Point::new(9., 6.));
            if matches!(spec.geometry, DraftingGeometry::Fill { .. }) {
                click_world(&ctx, &mut app, rect, Point::new(9., 9.));
            }
            frame(
                &ctx,
                &mut app,
                vec![Event::Key {
                    key: Key::Enter,
                    physical_key: Some(Key::Enter),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        assert_eq!(app.host.document.editor.project.elements.len(), 2);
        let created = &app.host.document.editor.project.elements[1];
        assert_ne!(created.id, id);
        let Shape::Drafting { spec: created } = &created.shape else {
            panic!("wrong creation family")
        };
        assert_eq!(created.style, spec.style);
        assert!(created.source_identity.is_none());
        match &created.geometry {
            DraftingGeometry::Annotation { .. }
            | DraftingGeometry::Spline { .. }
            | DraftingGeometry::GridElement { .. } => {
                panic!("unexpected annotation pickup")
            }
            DraftingGeometry::Text {
                position,
                text,
                height,
                angle_degrees,
                width_factor,
            } => {
                assert!(position.distance(point) < 1e-6);
                assert_eq!(text, "Picked text");
                assert_eq!((*height, *angle_degrees, *width_factor), (0.6, 45., 1.5));
            }
            DraftingGeometry::Point { position } => assert!(position.distance(point) < 1e-6),
            DraftingGeometry::Path { points, .. } => assert!(points[0].distance(point) < 1e-6),
            DraftingGeometry::Fill { rings } => assert!(rings[0][0].distance(point) < 1e-6),
        }
        frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(
            app.drafting_ui.active.is_none(),
            "completed drawing exits on Escape"
        );
        // Explicit shortcuts still work after exit.
        frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::V,
                physical_key: Some(Key::V),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(app.drafting_ui.active.is_none());
        assert_eq!(app.host.document.editor.undo.len(), 1);
        app.host.document.editor.undo();
        assert_eq!(
            app.host.document.editor.project.elements,
            vec![original.clone()]
        );
        app.host.document.editor.redo();
        assert_eq!(app.host.document.editor.project.elements.len(), 2);
    }
}

#[test]
fn drafting_pickup_obeys_transfer_scope_and_escape_discards_only_the_pending_points() {
    let (ctx, mut app, id) = setup(text_spec("Must not be copied"));
    app.host.document.editor.project.transfer_settings.sets[0].groups =
        [crate::transfer::GROUP_MATERIAL_LAYER.to_string()]
            .into_iter()
            .collect();
    app.execute_transfer(false, Some(id));
    let session = app.drafting_ui.active.as_ref().unwrap();
    let DraftingGeometry::Text {
        text,
        height,
        angle_degrees,
        width_factor,
        ..
    } = &session.preset.spec.geometry
    else {
        panic!()
    };
    assert_eq!(
        (text.as_str(), *height, *angle_degrees, *width_factor),
        ("Text", 1., 0., 1.)
    );
    let original = app.host.document.editor.project.clone();
    frame(
        &ctx,
        &mut app,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        app.drafting_ui.active.is_none(),
        "idle drawing exits on Escape"
    );
    app.activate_named_tool("Arrow");
    assert!(
        app.drafting_ui.active.is_none(),
        "explicit Arrow activation exits drawing"
    );
    assert_eq!(app.host.document.editor.project, original);
    assert!(app.host.document.editor.undo.is_empty());
}
#[test]
fn drafting_escape_cancels_points_then_exits_idle_session() {
    let (ctx, mut app, id) = setup(DraftingSpec {
        geometry: DraftingGeometry::Path {
            points: vec![Point::new(1., 2.), Point::new(3., 2.)],
            arcs: vec![],
        },
        style: Default::default(),
        source_identity: None,
    });
    app.execute_transfer(false, Some(id));
    frame(&ctx, &mut app, vec![]);
    let before = app.host.document.editor.project.clone();
    let rect = Rect::from_min_max(pos2(8., 8.), pos2(992., 892.));
    click_world(&ctx, &mut app, rect, Point::new(6., 6.));
    click_world(&ctx, &mut app, rect, Point::new(9., 6.));
    assert_eq!(
        app.drafting_ui
            .active
            .as_ref()
            .unwrap()
            .input
            .points()
            .len(),
        2
    );
    let escape = || Event::Key {
        key: Key::Escape,
        physical_key: Some(Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    frame(&ctx, &mut app, vec![escape()]);
    assert!(
        app.drafting_ui
            .active
            .as_ref()
            .unwrap()
            .input
            .points()
            .is_empty()
    );
    assert!(app.host.document.editor.project == before);
    frame(&ctx, &mut app, vec![escape()]);
    assert!(app.drafting_ui.active.is_none());
    assert_eq!(app.host.document.editor.tool, Tool::Select);
    assert!(app.host.document.editor.project == before);
    assert!(app.host.document.editor.undo.is_empty());
}

fn text_shape<'a>(shape: &'a egui::Shape, text: &str) -> Option<&'a egui::epaint::TextShape> {
    match shape {
        egui::Shape::Text(t) if t.galley.text() == text => Some(t),
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| text_shape(s, text)),
        _ => None,
    }
}
fn text_position(shapes: &[egui::epaint::ClippedShape], text: &str) -> Pos2 {
    shapes
        .iter()
        .find_map(|s| text_shape(&s.shape, text))
        .map(|s| s.pos + s.galley.size() / 2.)
        .expect(text)
}
fn click(ctx: &Context, app: &mut AtelierApp, position: Pos2) {
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            vec![
                Event::PointerMoved(position),
                Event::PointerButton {
                    pos: position,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn drafting_plan_paints_actual_text_and_hole_aware_fill() {
    let (ctx, mut app, _) = setup(text_spec("CAD 中文文字"));
    app.host.document.editor.project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::Fill {
                    rings: vec![
                        vec![
                            Point::new(0., 0.),
                            Point::new(10., 0.),
                            Point::new(10., 10.),
                            Point::new(0., 10.),
                        ],
                        vec![
                            Point::new(3., 3.),
                            Point::new(7., 3.),
                            Point::new(7., 7.),
                            Point::new(3., 7.),
                        ],
                    ],
                },
                style: DraftingStyle {
                    fill_rgb: Some([210, 140, 70]),
                    ..Default::default()
                },
                source_identity: None,
            },
        },
    );
    let out = frame(&ctx, &mut app, vec![]);
    let text = out
        .shapes
        .iter()
        .find_map(|s| text_shape(&s.shape, "CAD 中文文字"))
        .expect("glyph text, not a proxy rectangle");
    assert!((text.angle + 45_f32.to_radians()).abs() < 1e-6);
    let mut area = 0.;
    for shape in &out.shapes {
        if let egui::Shape::Mesh(mesh) = &shape.shape
            && mesh
                .vertices
                .first()
                .is_some_and(|v| v.color == Color32::from_rgb(210, 140, 70))
        {
            for indices in mesh.indices.chunks_exact(3) {
                let a = mesh.vertices[indices[0] as usize].pos;
                let b = mesh.vertices[indices[1] as usize].pos;
                let c = mesh.vertices[indices[2] as usize].pos;
                area +=
                    f64::from(((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs()) / 2.;
            }
        }
    }
    assert!(
        (area / app.plan_scale.powi(2) - 84.).abs() < 1e-4,
        "hole must remain empty: {area}"
    );
}

#[test]
fn drafting_reference_text_uses_real_glyphs_rotation_color_and_opacity() {
    let spec = text_spec("Rotated reference text");
    let (ctx, mut app, _) = setup(spec.clone());
    app.trace.reference_color = Some([31, 71, 121]);
    app.trace.reference_opacity = 91;
    app.trace.rotation_deg = 30.;
    app.trace.offset = Point::new(2., -3.);
    app.host
        .document
        .editor
        .project
        .plan_options
        .orientation_degrees = 15.;
    let geometry = spec.snapshot(0.).unwrap();
    let mut out = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.))),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                app.paint_drafting_snapshot(
                    ui.painter(),
                    ui.available_rect_before_wrap(),
                    &spec,
                    &geometry,
                    false,
                    Some(Point::default()),
                )
            });
        },
    );
    out.textures_delta.clear();
    let shape = out
        .shapes
        .iter()
        .find_map(|s| text_shape(&s.shape, "Rotated reference text"))
        .unwrap();
    assert!((shape.angle + 90_f32.to_radians()).abs() < 1e-6);
    assert_eq!(
        shape.fallback_color,
        Color32::from_rgb(31, 71, 121).gamma_multiply(91. / 255.)
    );
}

#[test]
fn drafting_properties_apply_cancel_and_invalid_value_use_shared_editor_transaction() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, id) = setup(text_spec("Original text"));
        app.language = language;
        let original = app.host.document.editor.project.elements[0].clone();
        app.element_settings = Some(original.clone());
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        // Edit the actual text field; the accepted draft still needs the dialog Apply.
        let out = frame(&ctx, &mut app, vec![]);
        let bounds = out
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .find_map(|(_, node)| {
                (node.value() == Some("Original text"))
                    .then(|| node.bounds())
                    .flatten()
            })
            .expect("editable drafting text field");
        let at = pos2((bounds.x0 + bounds.x1) / 2., (bounds.y0 + bounds.y1) / 2.);
        click(&ctx, &mut app, at);
        let modifiers = Modifiers {
            mac_cmd: true,
            command: true,
            ..Default::default()
        };
        frame(
            &ctx,
            &mut app,
            vec![
                Event::ModifiersChanged(modifiers),
                Event::Key {
                    key: Key::A,
                    physical_key: Some(Key::A),
                    pressed: true,
                    repeat: false,
                    modifiers,
                },
                Event::Key {
                    key: Key::A,
                    physical_key: Some(Key::A),
                    pressed: false,
                    repeat: false,
                    modifiers,
                },
                Event::Text("Edited drawing text".into()),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
        );
        let out = frame(&ctx, &mut app, vec![]);
        assert_eq!(app.host.document.editor.project.elements[0], original);
        click(
            &ctx,
            &mut app,
            text_position(&out.shapes, language.translate("Apply")),
        );
        assert_eq!(app.host.document.editor.undo.len(), 1);
        assert_eq!(app.host.document.editor.project.elements[0].id, id);
        let committed = app.host.document.editor.project.elements[0].clone();
        if let Shape::Drafting { spec } = &mut app.element_settings.as_mut().unwrap().shape
            && let DraftingGeometry::Text { height, .. } = &mut spec.geometry
        {
            *height = -1.;
        }
        let out = frame(&ctx, &mut app, vec![]);
        click(
            &ctx,
            &mut app,
            text_position(&out.shapes, language.translate("Apply")),
        );
        assert!(!app.element_settings_error.is_empty());
        assert_eq!(app.host.document.editor.project.elements[0], committed);
        let out = frame(&ctx, &mut app, vec![]);
        click(
            &ctx,
            &mut app,
            text_position(&out.shapes, language.translate("Cancel")),
        );
        assert!(app.element_settings.is_none());
        app.host.document.editor.undo();
        assert_eq!(app.host.document.editor.project.elements[0], original);
        app.host.document.editor.redo();
        assert_eq!(app.host.document.editor.project.elements[0], committed);
    }
}

fn click_world(ctx: &Context, app: &mut AtelierApp, rect: Rect, point: Point) {
    let position = app.screen(rect, point);
    click(ctx, app, position);
}

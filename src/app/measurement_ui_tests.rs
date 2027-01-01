use super::*;
use crate::view_settings::DimensionStyle;

fn key(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}
fn frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) {
    let mut output = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| {
            app.shortcuts(ui.ctx());
            egui::CentralPanel::default().show(ui, |ui| {
                app.workbench
                    .panel_rects
                    .insert("measurement.test".into(), ui.available_rect_before_wrap());
                if app.view == View::Model {
                    app.model_view(ui);
                } else {
                    app.plan(ui);
                }
            });
        },
    );
    output.textures_delta.clear();
}

#[test]
fn measurement_mouse_input_snaps_visible_prism_bottom_and_top_without_modifying_model() {
    let (ctx, mut app) = setup(true);
    let mut project = Project::default();
    project.add(
        0,
        Material::Concrete,
        Shape::ConceptMass {
            spec: crate::concept_mass::ConceptMassSpec {
                deformation: vec![],
                polyhedron: None,
                outline: vec![
                    Point::new(54500., 50300.),
                    Point::new(54557., 50300.),
                    Point::new(54557., 50310.),
                    Point::new(54500., 50310.),
                ],
                holes: vec![],
                arcs: vec![],
                hole_arcs: vec![],
                height: 21.,
                bottom_offset: 0.,
                exclude_from_gfa: false,
                imported_open_surface: false,
            },
        },
    );
    app.host.document.editor = Editor::new(project);
    app.host.document.editor.snap = true;
    app.camera = geometry::Camera {
        yaw: -1.05,
        pitch: 0.65,
        span: 80.,
        target: glam::DVec3::new(54528.5, 50305., 10.5),
    };
    let before = app.host.document.editor.project.clone();
    frame(&ctx, &mut app, vec![key(Key::M)]);
    let r = app.workbench.panel_rects["measurement.test"];
    let projected = |point| {
        let q = app
            .camera
            .matrix(r.aspect_ratio().into())
            .project_point3(point);
        pos2(
            r.left() + (q.x as f32 + 1.) * r.width() * 0.5 + 2.,
            r.top() + (1. - q.y as f32) * r.height() * 0.5,
        )
    };
    let bottom = glam::DVec3::new(54557., 50300., 0.);
    let top = glam::DVec3::new(54557., 50300., 21.);
    let a = projected(bottom);
    let b = projected(top);
    click(&ctx, &mut app, a);
    frame(&ctx, &mut app, vec![Event::PointerMoved(b)]);
    assert_eq!(app.host.measurement.points(), &[bottom]);
    assert_eq!(app.host.measurement.cursor(), Some(top));
    let reading = app.host.measurement.reading().unwrap().unwrap();
    assert_eq!(reading.distance_m, 21.);
    assert_eq!(reading.xy_projection_m, 0.);
    click(&ctx, &mut app, b);
    assert_eq!(app.host.measurement.points(), &[bottom, top]);
    frame(&ctx, &mut app, vec![key(Key::Escape)]);
    assert!(!app.host.measurement.active());
    assert_eq!(app.host.document.editor.project, before);
    assert!(app.host.document.editor.undo.is_empty());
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
fn setup(model: bool) -> (Context, AtelierApp) {
    let ctx = Context::default();
    let mut app = AtelierApp::from_renderer(None, "Measure events".into());
    app.recovery_slot = None;
    app.host.document.editor = Editor::new(Project::default());
    app.host
        .document
        .editor
        .project
        .plan_options
        .dimension_style = DimensionStyle::PlainMillimeter;
    app.host.document.editor.snap = false;
    if model {
        app.host.document.editor.project.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(-100., -100.),
                max: Point::new(100., 100.),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        app.view = View::Model;
    } else {
        app.view = View::Plan;
    }
    frame(&ctx, &mut app, vec![]);
    (ctx, app)
}

#[test]
fn measurement_events_both_views_confirm_three_four_five_and_cancel_without_editing() {
    for model in [false, true] {
        let (ctx, mut app) = setup(model);
        let before = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        let tool = app.host.document.editor.tool;
        frame(&ctx, &mut app, vec![key(Key::M)]);
        assert!(
            app.host.measurement.active(),
            "M activates measure, model={model}"
        );
        click(&ctx, &mut app, pos2(500., 400.));
        assert_eq!(
            app.host.measurement.points().len(),
            1,
            "first click, model={model}"
        );
        let anchor = app.host.measurement.points()[0];
        frame(
            &ctx,
            &mut app,
            vec![
                key(Key::X),
                Event::Text("x".into()),
                Event::Text("3000".into()),
            ],
        );
        frame(
            &ctx,
            &mut app,
            vec![
                key(Key::Y),
                Event::Text("y".into()),
                Event::Text("4000".into()),
            ],
        );
        frame(&ctx, &mut app, vec![key(Key::Enter)]);
        assert_eq!(
            app.host.measurement.points().len(),
            2,
            "numeric Enter, model={model}"
        );
        let end = app.host.measurement.points()[1];
        assert!((end.x - anchor.x - 3.).abs() < 1e-9 && (end.y - anchor.y - 4.).abs() < 1e-9);
        assert_eq!(end.z, anchor.z);
        assert!(
            (app.host
                .measurement
                .reading()
                .unwrap()
                .unwrap()
                .cumulative_m
                - 5.)
                .abs()
                < 1e-9
        );
        frame(&ctx, &mut app, vec![key(Key::Escape)]);
        assert!(!app.host.measurement.active());
        assert_eq!(app.host.document.editor.project, before);
        assert_eq!(app.host.document.editor.revision, revision);
        assert_eq!(app.host.document.editor.tool, tool);
        assert!(app.host.document.editor.undo.is_empty());
    }
}

#[test]
fn measurement_owns_drawing_clicks_and_two_stage_numeric_escape() {
    let (ctx, mut app) = setup(false);
    app.activate_named_tool("Wall");
    let before = app.host.document.editor.project.clone();
    frame(&ctx, &mut app, vec![key(Key::M)]);
    click(&ctx, &mut app, pos2(400., 350.));
    frame(
        &ctx,
        &mut app,
        vec![key(Key::X), Event::Text("invalid".into())],
    );
    frame(&ctx, &mut app, vec![key(Key::Enter)]);
    assert_eq!(app.host.measurement.points().len(), 1);
    frame(&ctx, &mut app, vec![key(Key::Escape)]);
    assert!(app.host.measurement.active());
    frame(&ctx, &mut app, vec![key(Key::Escape)]);
    assert!(!app.host.measurement.active());
    assert_eq!(app.host.document.editor.tool, Tool::Wall);
    assert!(app.host.document.editor.anchor.is_none());
    assert_eq!(app.host.document.editor.project, before);
}

#[test]
fn measurement_model_polar_inclination_keeps_thirteen_distinct_from_five_and_survives_tab() {
    for angle in [67.380135_f64, -67.380135_f64] {
        let (ctx, mut app) = setup(true);
        frame(&ctx, &mut app, vec![key(Key::M)]);
        click(&ctx, &mut app, pos2(500., 400.));
        let anchor = app.host.measurement.points()[0];
        frame(
            &ctx,
            &mut app,
            vec![key(Key::D), Event::Text("13000".into())],
        );
        frame(
            &ctx,
            &mut app,
            vec![key(Key::A), Event::Text(angle.to_string())],
        );
        let reading = app.host.measurement.reading().unwrap().unwrap();
        // Independent 5-12-13 expectations; input angle is deliberately rounded.
        assert!((reading.distance_m - 13.).abs() < 1e-8);
        assert!((reading.xy_projection_m - 5.).abs() < 1e-6);
        assert!((reading.delta_m.z - angle.signum() * 12.).abs() < 1e-6);
        frame(&ctx, &mut app, vec![key(Key::Tab)]);
        let after_tab = app.host.measurement.reading().unwrap().unwrap();
        assert!((after_tab.delta_m.z - reading.delta_m.z).abs() < 1e-8);
        frame(&ctx, &mut app, vec![key(Key::Enter)]);
        assert_eq!(app.host.measurement.points().len(), 2);
        assert!(
            (app.host.measurement.points()[1].z - anchor.z - angle.signum() * 12.).abs() < 1e-6
        );
        for _ in 0..3 {
            frame(&ctx, &mut app, vec![]);
        }
        let settled = app.host.measurement.reading().unwrap().unwrap();
        assert_eq!(
            settled.distance_m, 0.,
            "keyboard acceptance stays at its new reference until pointer moves"
        );
        assert!((settled.cumulative_m - 13.).abs() < 1e-6);
    }
}

#[test]
fn measurement_plan_angle_selection_preserves_negative_y_until_angle_is_edited() {
    let (ctx, mut app) = setup(false);
    frame(&ctx, &mut app, vec![key(Key::M)]);
    click(&ctx, &mut app, pos2(400., 350.));
    frame(&ctx, &mut app, vec![Event::PointerMoved(pos2(700., 600.))]);
    let before = app.host.measurement.reading().unwrap().unwrap();
    assert!(before.delta_m.y < 0.);
    frame(&ctx, &mut app, vec![key(Key::A)]);
    let selected = app.host.measurement.reading().unwrap().unwrap();
    assert!((before.delta_m - selected.delta_m).length() < 1e-8);
    frame(&ctx, &mut app, vec![Event::Text("30".into())]);
    let edited = app.host.measurement.reading().unwrap().unwrap();
    assert!(edited.delta_m.x > 0. && edited.delta_m.y > 0.);
    assert!((edited.distance_m - before.distance_m).abs() < 1e-8);
}

#[test]
fn measurement_shift_m_uses_the_same_registered_command_and_personal_binding_can_unbind_both() {
    use crate::workbench::shortcuts::{self, Chord};
    assert_eq!(
        shortcuts::default_keys("tool.measure"),
        vec![
            Chord::new("M", false, false, false),
            Chord::new("M", false, false, true)
        ]
    );
    let mut bindings = vec![];
    shortcuts::assign(&mut bindings, "tool.measure", Some(vec![])).unwrap();
    assert!(shortcuts::keys(&bindings, "tool.measure").is_empty());
    let (ctx, mut app) = setup(false);
    frame(
        &ctx,
        &mut app,
        vec![
            Event::ModifiersChanged(Modifiers::SHIFT),
            Event::Key {
                key: Key::M,
                physical_key: Some(Key::M),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::SHIFT,
            },
        ],
    );
    assert!(app.host.measurement.active());
    assert_eq!(app.host.document.editor.tool, Tool::Select);
}

#[test]
fn measurement_leaving_view_or_choosing_tool_cannot_keep_a_stale_input_owner() {
    for change_view in [false, true] {
        let (ctx, mut app) = setup(false);
        frame(&ctx, &mut app, vec![key(Key::M)]);
        click(&ctx, &mut app, pos2(400., 350.));
        let before = app.host.document.editor.project.clone();
        if change_view {
            app.view = View::Model;
        } else {
            app.host.document.editor.set_tool(Tool::Slab);
        }
        frame(&ctx, &mut app, vec![]);
        assert!(!app.host.measurement.active());
        assert!(app.host.measurement.points().is_empty());
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.host.document.editor.undo.is_empty());
    }
}

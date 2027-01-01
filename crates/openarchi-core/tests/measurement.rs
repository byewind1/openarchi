use glam::DVec3;
use openarchi_core::{
    application_host::{ApplicationHost, HostCommand},
    command::ModelCommand,
    measurement::{
        MeasurementAction as A, MeasurementError as E, MeasurementSession, MeasurementSpace,
    },
    model::Point,
    storage,
};

fn session(space: MeasurementSpace) -> MeasurementSession {
    let mut s = MeasurementSession::default();
    s.synchronize(10, 20);
    s.apply(A::Begin(space)).unwrap();
    s
}

#[test]
fn plan_live_path_and_temporarily_closed_area_use_model_metres() {
    let mut s = session(MeasurementSpace::Plan);
    s.apply(A::Accept(DVec3::ZERO)).unwrap();
    s.apply(A::Move(Some(DVec3::new(3., 4., 0.)))).unwrap();
    let r = s.reading().unwrap().unwrap();
    assert_eq!(r.distance_m, 5.);
    assert_eq!(r.cumulative_m, 5.);
    assert_eq!(r.algebraic_plan_area_m2, None);
    s.apply(A::Accept(DVec3::new(3., 4., 0.))).unwrap();
    s.apply(A::Move(Some(DVec3::new(6., 4., 0.)))).unwrap();
    let r = s.reading().unwrap().unwrap();
    assert_eq!(r.distance_m, 3.);
    assert_eq!(r.cumulative_m, 8.);
    assert_eq!(r.algebraic_plan_area_m2, Some(6.));
    assert_eq!(s.points().len(), 2); // live input has not become a confirmed node
    s.apply(A::Accept(DVec3::new(6., 4., 0.))).unwrap();
    let r = s.reading().unwrap().unwrap();
    assert_eq!(r.distance_m, 0.);
    assert_eq!(r.cumulative_m, 8.);
    assert_eq!(r.algebraic_plan_area_m2, Some(6.));
    s.apply(A::Move(None)).unwrap();
    assert_eq!(s.reading().unwrap().unwrap(), r);
}

#[test]
fn spatial_length_is_distinct_from_xy_projection_and_plan_area() {
    let mut s = session(MeasurementSpace::Model);
    s.apply(A::Accept(DVec3::new(7., -9., 21.))).unwrap();
    s.apply(A::Move(Some(DVec3::new(10., -5., 33.)))).unwrap();
    let r = s.reading().unwrap().unwrap();
    // Independent Pythagorean triple: 3²+4²+12² = 169.
    assert_eq!(r.delta_m, DVec3::new(3., 4., 12.));
    assert_eq!(r.distance_m, 13.);
    assert_eq!(r.xy_projection_m, 5.);
    assert_eq!(r.cumulative_m, 13.);
    assert_eq!(r.position_m.z, 33.); // world elevation, not a substituted ΔZ
    assert_eq!(r.algebraic_plan_area_m2, None);
    s.apply(A::Accept(r.position_m)).unwrap();
    s.apply(A::Move(Some(DVec3::new(10., -5., 21.)))).unwrap();
    let r = s.reading().unwrap().unwrap();
    assert_eq!(r.distance_m, 12.);
    assert_eq!(r.xy_projection_m, 0.);
    assert_eq!(r.cumulative_m, 25.);
}

#[test]
fn georeferenced_translation_and_reversed_winding_preserve_small_area() {
    for origin in [
        DVec3::ZERO,
        DVec3::new(1_000_000_000., -2_000_000_000., 500.),
    ] {
        for vertices in [
            [DVec3::ZERO, DVec3::new(3., 4., 0.), DVec3::new(6., 4., 0.)],
            [DVec3::ZERO, DVec3::new(6., 4., 0.), DVec3::new(3., 4., 0.)],
        ] {
            let mut s = session(MeasurementSpace::Plan);
            for p in vertices {
                s.apply(A::Accept(origin + p)).unwrap();
            }
            assert_eq!(
                s.reading().unwrap().unwrap().algebraic_plan_area_m2,
                Some(6.)
            );
        }
    }
}

#[test]
fn rejected_input_is_atomic_and_document_replacement_cannot_reuse_old_points() {
    let mut s = session(MeasurementSpace::Plan);
    s.apply(A::Accept(DVec3::ZERO)).unwrap();
    s.apply(A::Move(Some(DVec3::new(3., 4., 0.)))).unwrap();
    let before = s.clone();
    for action in [
        A::Move(Some(DVec3::new(f64::NAN, 0., 0.))),
        A::Accept(DVec3::new(0., 0., f64::INFINITY)),
        A::Accept(DVec3::new(0., 0., 2.)),
    ] {
        assert_eq!(s.apply(action), Err(E::InvalidPoint));
        assert_eq!(s, before);
    }
    s.synchronize(10, 20);
    assert_eq!(s, before);
    s.synchronize(11, 20);
    assert!(!s.active());
    assert!(s.points().is_empty());
    assert_eq!(s.apply(A::Accept(DVec3::ZERO)), Err(E::Inactive));
    s.apply(A::Begin(MeasurementSpace::Model)).unwrap();
    s.apply(A::Accept(DVec3::ZERO)).unwrap();
    s.synchronize(11, 21);
    assert!(!s.active());
}

#[test]
fn measurement_leaves_unsaved_project_selection_real_redo_and_save_snapshot_unchanged() {
    let mut host = ApplicationHost::new(storage::startup_example());
    let id = host.document.editor.project.elements[0].id;
    for (n, dx) in [(0, 0.25), (1, 0.5)] {
        host.dispatch(
            host.context(),
            HostCommand::Apply {
                request_id: format!("measurement-baseline-{n}"),
                commands: vec![ModelCommand::MoveElements {
                    ids: vec![id],
                    offset: Point::new(dx, 0.),
                }],
            },
        )
        .unwrap();
    }
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    host.document.editor.set_selection(vec![id]);
    assert!(host.document.editor.dirty());
    assert!(!host.document.editor.redo.is_empty());
    let project = host.document.editor.project.clone();
    let context = host.context();
    let undo = host.document.editor.undo.len();
    let redo = host.document.editor.redo.len();
    let saved = host.project_snapshot_for_save().collect().unwrap();
    for space in [MeasurementSpace::Plan, MeasurementSpace::Model] {
        host.measure(context, A::Begin(space)).unwrap();
        host.measure(context, A::Accept(DVec3::ZERO)).unwrap();
        for i in 0..500 {
            host.measure(context, A::Move(Some(DVec3::new(f64::from(i), 4., 0.))))
                .unwrap();
        }
        let before = host.measurement.clone();
        let mut foreign = context;
        foreign.session += 1;
        assert_eq!(host.measure(foreign, A::Finish), Err(E::ContextChanged));
        assert_eq!(host.measurement, before);
        host.measure(context, A::Clear).unwrap();
        assert!(host.measurement.active());
        assert!(host.measurement.points().is_empty());
        host.measure(context, A::Finish).unwrap();
    }
    assert_eq!(host.context(), context);
    assert_eq!(host.document.editor.project, project);
    assert_eq!(host.document.editor.selection_ids(), vec![id]);
    assert_eq!(
        (
            host.document.editor.undo.len(),
            host.document.editor.redo.len()
        ),
        (undo, redo)
    );
    assert!(host.document.editor.dirty());
    assert_eq!(host.project_snapshot_for_save().collect().unwrap(), saved);
    host.dispatch(context, HostCommand::Redo).unwrap(); // retained history is executable
    assert_ne!(host.document.editor.project, project);
}

#[test]
fn model_surface_point_is_on_real_nearest_solid_and_selection_keeps_its_identity() {
    use openarchi_core::{
        concept_mass::ConceptMassSpec,
        editor::Editor,
        geometry::{Camera, ModelViewFilter},
        model::{Material, Project, Shape},
    };
    let mut project = Project::default();
    let mut ids = Vec::new();
    for y in [0., 5.] {
        ids.push(project.add(
            0,
            Material::Concrete,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    deformation: vec![],
                    polyhedron: None,
                    outline: vec![
                        Point::new(0., y),
                        Point::new(4., y),
                        Point::new(4., y + 4.),
                        Point::new(0., y + 4.),
                    ],
                    holes: vec![],
                    arcs: vec![],
                    hole_arcs: vec![],
                    height: 3.,
                    bottom_offset: 0.,
                    exclude_from_gfa: false,
                    imported_open_surface: false,
                },
            },
        ));
    }
    let editor = Editor::new(project);
    let camera = Camera {
        yaw: -std::f64::consts::FRAC_PI_2,
        pitch: 0.,
        span: 10.,
        target: DVec3::new(2., 2., 1.5),
    };
    let filter = ModelViewFilter::default();
    let hit = editor
        .model_surface_hit(&camera, [0., 0.], 1., filter)
        .unwrap()
        .unwrap();
    assert_eq!(hit.element_id, ids[0]);
    // Axis-aligned 4×4×3 prism: front plane is y=0. No measured function
    // constructs this expectation or substitutes the z=0 ground plane.
    assert!((hit.position_m - DVec3::new(2., 0., 1.5)).length() < 1e-10);
    assert!(hit.ray_distance_m > 0.);
    assert_eq!(
        editor
            .pick_model(&camera, [0., 0.], 1., ModelViewFilter::default())
            .unwrap(),
        Some(hit.element_id)
    );
    let camera = Camera {
        target: DVec3::new(20., 2., 1.5),
        ..camera
    };
    assert!(
        editor
            .model_surface_hit(&camera, [0., 0.], 1., ModelViewFilter::default())
            .unwrap()
            .is_none()
    );
}

#[test]
fn spatial_endpoint_input_uses_authored_vertices_at_multiple_origins_and_zoom_levels() {
    use openarchi_core::{
        concept_mass::ConceptMassSpec,
        editor::Editor,
        geometry::{Camera, ModelViewFilter},
        model::{Material, Project, Shape},
    };
    // Solid creation currently limits local coordinates to 100 km; the pure
    // measurement service's separate 1e9 test is not a solid-input claim.
    for offset in [0., 54_500., 99_900.] {
        let mut project = Project::default();
        let id = project.add(
            0,
            Material::Concrete,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    deformation: vec![],
                    polyhedron: None,
                    outline: vec![
                        Point::new(offset, offset),
                        Point::new(offset + 57., offset),
                        Point::new(offset + 57., offset + 10.),
                        Point::new(offset, offset + 10.),
                    ],
                    holes: vec![],
                    arcs: vec![],
                    hole_arcs: vec![],
                    height: 21.,
                    bottom_offset: 2.,
                    exclude_from_gfa: false,
                    imported_open_surface: false,
                },
            },
        );
        let editor = Editor::new(project);
        for span in [80., 160.] {
            let camera = Camera {
                yaw: -1.05,
                pitch: 0.65,
                span,
                target: DVec3::new(offset + 28.5, offset + 5., 12.5),
            };
            let mut s = session(MeasurementSpace::Model);
            for z in [2., 23.] {
                let expected = DVec3::new(offset + 57., offset, z);
                let q = camera.matrix(1.5).project_point3(expected);
                // Pointer is deliberately 3 logical pixels away from the vertex.
                let ndc = [q.x + 6. / 1200., q.y];
                let hit = editor
                    .model_input_hit(&camera, ndc, [1200., 800.], 6., ModelViewFilter::default())
                    .unwrap()
                    .unwrap();
                assert!(hit.endpoint, "origin={offset}, span={span}, z={z}: {hit:?}");
                assert_eq!(hit.element_id, id);
                assert_eq!(hit.position_m, expected);
                s.apply(A::Accept(hit.position_m)).unwrap();
                assert!(
                    !editor
                        .model_input_hit(
                            &camera,
                            ndc,
                            [1200., 800.],
                            0.,
                            ModelViewFilter::default()
                        )
                        .unwrap()
                        .is_some_and(|h| h.endpoint)
                );
            }
            assert_eq!(s.reading().unwrap().unwrap().cumulative_m, 21.);
        }
    }
}

#[test]
fn endpoint_input_rejects_occluded_hidden_and_clipped_vertices() {
    use openarchi_core::{
        concept_mass::ConceptMassSpec,
        editor::{Editor, MarqueeArea, MarqueeScope},
        geometry::{Camera, ModelViewFilter},
        model::{Material, Project, Shape},
    };
    let mut project = Project::default();
    for y in [0., 5.] {
        project.add(
            0,
            Material::Concrete,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    deformation: vec![],
                    polyhedron: None,
                    outline: vec![
                        Point::new(0., y),
                        Point::new(4., y),
                        Point::new(4., y + 4.),
                        Point::new(0., y + 4.),
                    ],
                    holes: vec![],
                    arcs: vec![],
                    hole_arcs: vec![],
                    height: 3.,
                    bottom_offset: 0.,
                    exclude_from_gfa: false,
                    imported_open_surface: false,
                },
            },
        );
    }
    let editor = Editor::new(project);
    let camera = Camera {
        yaw: -std::f64::consts::FRAC_PI_2,
        pitch: 0.,
        span: 10.,
        target: DVec3::new(2., 2., 1.5),
    };
    let hidden = DVec3::new(0., 5., 3.);
    let q = camera.matrix(1.).project_point3(hidden);
    let hit = editor
        .model_input_hit(
            &camera,
            [q.x, q.y],
            [800., 800.],
            6.,
            ModelViewFilter::default(),
        )
        .unwrap()
        .unwrap();
    assert!(!hit.endpoint); // front face occludes the exact rear authored corner
    assert_eq!(hit.element_id, editor.project.elements[0].id);
    let front = DVec3::new(4., 0., 3.);
    let q = camera.matrix(1.).project_point3(front);
    let area = MarqueeArea::new(
        vec![
            Point::new(-1., -1.),
            Point::new(5., -1.),
            Point::new(5., 10.),
            Point::new(-1., 10.),
        ],
        MarqueeScope::AllStories,
        0,
    )
    .unwrap();
    let area = MarqueeArea {
        z_range: Some((0., 2.)),
        ..area
    };
    assert!(
        editor
            .model_input_hit(
                &camera,
                [q.x, q.y],
                [800., 800.],
                6.,
                ModelViewFilter {
                    marquee: Some(&area),
                    ..Default::default()
                }
            )
            .unwrap()
            .is_none()
    );
    assert!(
        editor
            .model_input_hit(
                &camera,
                [q.x, q.y],
                [800., 800.],
                6.,
                ModelViewFilter {
                    selection_only: true,
                    selected: &[],
                    ..Default::default()
                }
            )
            .unwrap()
            .is_none()
    );
}

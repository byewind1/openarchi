use openarchi_core::{
    automation_registry::{DiscoveredBatch, NativeBatch},
    command::ModelCommand,
    concept_mass::ConceptMassSpec,
    editor::Editor,
    model::{Material, Point, Project, Shape},
    spatial_edit::SpatialPatch,
};
use serde_json::{Value, json};

fn ring(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
    vec![
        Point::new(x, y),
        Point::new(x + w, y),
        Point::new(x + w, y + h),
        Point::new(x, y + h),
    ]
}
fn source() -> Editor {
    let mut p = Project::default();
    p.add(
        0,
        Material::Timber,
        Shape::ConceptMass {
            spec: ConceptMassSpec {
                outline: ring(-12., 3., 8., 6.),
                holes: vec![ring(-10., 5., 1., 2.)],
                height: 6.,
                bottom_offset: -1.25,
                ..Default::default()
            },
        },
    );
    p.add(
        0,
        Material::Plaster,
        Shape::Zone {
            spec: openarchi_core::zones::ZoneSpec {
                outline: ring(2., -9., 8., 6.),
                holes: vec![ring(4., -7., 2., 1.)],
                height: 3.4,
                bottom_offset: 0.6,
                purpose: "Teaching".into(),
                label_position: Some(Point::new(3., -8.)),
                surface: Default::default(),
            },
        },
    );
    p.validate().unwrap();
    Editor::new(p)
}
fn patch(id: u64, value: Value) -> Value {
    json!({"operation":"patch_spatial","target":{"kind":"existing","value":id},"patch":value})
}
fn prepare(
    e: &Editor,
    edits: Vec<Value>,
) -> Result<openarchi_core::model_service::PreparedChange, String> {
    let b: NativeBatch =
        serde_json::from_value(json!({"version":1,"edits":edits})).map_err(|e| e.to_string())?;
    e.prepare_batch_change(e.revision, &b.lower(e)?)
        .map_err(|e| e.message)
}
#[test]
fn ordered_partial_edits_preserve_full_elements_undo_redo_and_storage() {
    let mut e = source();
    let before = e.project.clone();
    let mass = before.elements[0].id;
    let zone = before.elements[1].id;
    let p = prepare(
        &e,
        vec![
            patch(mass, json!({"type":"concept_mass","height":13.75})),
            patch(mass, json!({"type":"concept_mass","bottom_offset":2.125})),
            patch(
                zone,
                json!({"type":"zone","name":"研讨室甲","purpose":"Seminar","height":4.25}),
            ),
        ],
    )
    .unwrap();
    assert_eq!(e.project, before);
    assert!(e.undo.is_empty());
    e.commit_change("spatial-ordered", &p).unwrap();
    let mut expected = before.clone();
    let Shape::ConceptMass { spec } = &mut expected.elements[0].shape else {
        panic!()
    };
    spec.height = 13.75;
    spec.bottom_offset = 2.125;
    expected.elements[1].name = "研讨室甲".into();
    let Shape::Zone { spec } = &mut expected.elements[1].shape else {
        panic!()
    };
    spec.height = 4.25;
    spec.purpose = "Seminar".into();
    assert_eq!(e.project.elements, expected.elements);
    assert_eq!(e.undo.len(), 1);
    let report = e.geometry_report();
    assert!(report.first_error().is_none(), "{report:?}");
    let saved = serde_json::to_vec(&e.project).unwrap();
    let reopened: Project = serde_json::from_slice(&saved).unwrap();
    reopened.validate().unwrap();
    assert_eq!(reopened, e.project);
    e.undo();
    assert_eq!(e.project, before);
    e.redo();
    assert_eq!(e.project.elements, expected.elements);
}
#[test]
fn atomic_failure_and_stale_baseline_do_not_change_model() {
    let mut e = source();
    let before = e.project.clone();
    let mass = before.elements[0].id;
    let zone = before.elements[1].id;
    for invalid in [
        json!({"type":"zone","height":0}),
        json!({"type":"zone","purpose":" "}),
        json!({"type":"concept_mass","height":4}),
        json!({"type":"zone"}),
        json!({"type":"zone","height":null}),
        json!({"type":"zone","width":4}),
    ] {
        assert!(
            prepare(
                &e,
                vec![
                    patch(mass, json!({"type":"concept_mass","height":9.})),
                    patch(zone, invalid)
                ]
            )
            .is_err()
        );
        assert_eq!(e.project, before);
        assert!(e.undo.is_empty());
    }
    let p = prepare(
        &e,
        vec![patch(mass, json!({"type":"concept_mass","height":9.}))],
    )
    .unwrap();
    e.apply(ModelCommand::MoveElements {
        ids: vec![zone],
        offset: Point::new(1., 2.),
    })
    .unwrap();
    let manual = e.project.clone();
    assert!(e.commit_change("stale-spatial", &p).is_err());
    assert_eq!(e.project, manual);
}
#[test]
fn discovered_temporary_target_and_exact_description() {
    let mut e = Editor::new(Project::default());
    let b:DiscoveredBatch=serde_json::from_value(json!({"version":1,"creates":[{"name":"new-space","story":0,"layer":1,"material":"plaster","geometry":{"command":"zone","parameters":{"space_name":"原名称","purpose":"Other","outline":[{"x":0,"y":0},{"x":6,"y":0},{"x":6,"y":5},{"x":0,"y":5}]}}}],"edits":[{"operation":"patch_spatial","target":{"kind":"temporary","value":"new-space"},"patch":{"type":"zone","height":5.5,"name":"新名称"}}]})).unwrap();
    let native = b.resolve().unwrap();
    let p = e
        .prepare_batch_change(0, &native.lower(&e).unwrap())
        .unwrap();
    e.commit_change("temporary-patch", &p).unwrap();
    assert_eq!(e.project.elements[0].name, "新名称");
    assert_eq!(
        openarchi_core::spatial_edit::capabilities(&e.project.elements[0])["height"],
        5.5
    );
    let d = openarchi_core::automation_registry::describe("patch_spatial").unwrap();
    assert_eq!(
        d["input_schema"]["properties"]["operation"]["const"],
        "patch_spatial"
    );
    assert!(
        d["input_schema"]["$defs"]
            .as_object()
            .unwrap()
            .contains_key("SpatialPatch")
    );
}
#[test]
fn many_offsets_heights_and_concave_courtyards_preserve_unmentioned_fields() {
    for i in 0..16 {
        let mut e = source();
        let id = e.project.elements[0].id;
        let Shape::ConceptMass { spec } = &mut e.project.elements[0].shape else {
            panic!()
        };
        spec.outline = vec![
            Point::new(0., 0.),
            Point::new(9., 0.),
            Point::new(9., 7.),
            Point::new(6., 7.),
            Point::new(6., 4.),
            Point::new(0., 4.),
        ];
        spec.holes = vec![ring(1., 1., 2., 1.)];
        spec.bottom_offset = -3. + i as f64 * 0.2;
        let source = e.project.elements[0].clone();
        let height = 0.25 + i as f64 * 3.125;
        let patch = SpatialPatch::ConceptMass {
            height: Some(height),
            bottom_offset: None,
            name: None,
            footprint: None,
        };
        e.apply(ModelCommand::PatchSpatialElement { id, patch })
            .unwrap();
        let mut expected = source;
        let Shape::ConceptMass { spec } = &mut expected.shape else {
            panic!()
        };
        spec.height = height;
        assert_eq!(e.project.elements[0], expected);
        let derived = openarchi_core::concept_mass::derive(&expected, 0.).unwrap();
        // Independent polygon arithmetic: L footprint 45 m² minus 2 m² courtyard.
        assert!((derived.volume_m3 - 43. * height).abs() < 1e-6);
    }
}

#[test]
fn curved_deformed_and_polyhedral_masses_keep_authored_topology() {
    use openarchi_core::concept_mass::{
        deformation::{VertexOffsets, control_points},
        surface,
    };
    for variant in 0..3 {
        let mut e = source();
        let original = e.project.elements[0].clone();
        let poly = if variant == 2 {
            Some(surface::promote(&original).unwrap())
        } else {
            None
        };
        let Shape::ConceptMass { spec } = &mut e.project.elements[0].shape else {
            panic!()
        };
        if variant == 0 {
            spec.arcs = vec![
                Some(openarchi_core::model::ArcSegment {
                    radius: 8.,
                    clockwise: false,
                    large_arc: false,
                }),
                None,
                None,
                None,
            ];
        } else if variant == 1 {
            spec.deformation = vec![VertexOffsets::default(); 8];
            spec.deformation[0].upper = [0.25, 0.1, 1.25];
            spec.deformation[2].lower = [0., 0., -0.25];
        } else {
            spec.polyhedron = poly;
        }
        spec.validate().unwrap();
        let before = e.project.elements[0].clone();
        let Shape::ConceptMass { spec: old } = &before.shape else {
            panic!()
        };
        let old_points = control_points(old, 0.);
        let id = before.id;
        let p = prepare(
            &e,
            vec![patch(
                id,
                json!({"type":"concept_mass","height":12.,"bottom_offset":2.}),
            )],
        )
        .unwrap();
        e.commit_change(&format!("topology-{variant}"), &p).unwrap();
        let Shape::ConceptMass { spec: new } = &e.project.elements[0].shape else {
            panic!()
        };
        assert!((new.envelope_height() - 12.).abs() < 1e-7);
        assert!((new.envelope_bottom() - 2.).abs() < 1e-7);
        assert_eq!(new.outline, old.outline);
        assert_eq!(new.holes, old.holes);
        assert_eq!(new.arcs, old.arcs);
        assert_eq!(new.hole_arcs, old.hole_arcs);
        let new_points = control_points(new, 0.);
        assert_eq!(old_points.len(), new_points.len());
        for (a, b) in old_points.iter().zip(&new_points) {
            for i in 0..2 {
                assert_eq!(a[i].x, b[i].x);
                assert_eq!(a[i].y, b[i].y);
            }
        }
        if let (Some(a), Some(b)) = (&old.polyhedron, &new.polyhedron) {
            assert_eq!(a.faces, b.faces);
        }
        assert!(e.geometry_report().first_error().is_none());
        e.undo();
        assert_eq!(e.project.elements[0], before);
    }
}

#[test]
fn locked_target_rejects_entire_batch_and_direct_shared_command() {
    let mut e = source();
    let layer = e.project.layers.new_layer("locked", None);
    e.project.elements[1].layer = openarchi_core::layers::ElementLayer(layer);
    e.project.layers.layer_mut(layer).unwrap().status.locked = true;
    let before = e.project.clone();
    let a = before.elements[0].id;
    let b = before.elements[1].id;
    assert!(
        prepare(
            &e,
            vec![
                patch(a, json!({"type":"concept_mass","height":8.})),
                patch(b, json!({"type":"zone","height":5.}))
            ]
        )
        .is_err()
    );
    assert!(
        e.apply(ModelCommand::PatchSpatialElement {
            id: b,
            patch: SpatialPatch::Zone {
                height: Some(5.),
                bottom_offset: None,
                name: None,
                purpose: None
            }
        })
        .is_err()
    );
    assert_eq!(e.project, before);
    assert!(e.undo.is_empty());
}

#[test]
fn service_preview_cancellation_receipt_and_manual_edit_undo_protection() {
    use openarchi_core::automation_change::{
        Cancel, ChangeService, Commit, Operation, PrepareNative,
    };
    let mut e = source();
    let before = e.project.clone();
    let id = before.elements[0].id;
    let mut service = ChangeService::new("spatial-lifecycle".into(), true);
    let target =
        openarchi_core::automation::ReadService::new("spatial-lifecycle".into()).target(&e);
    let change = || {
        serde_json::from_value::<NativeBatch>(
            json!({"version":1,"edits":[patch(id,json!({"type":"concept_mass","height":11.25}))]}),
        )
        .unwrap()
    };
    let p = service.prepare_native(
        &e,
        PrepareNative {
            target: target.clone(),
            expected_revision: e.revision,
            expected_context_revision: None,
            change: change(),
        },
    );
    assert_eq!(
        p["result"]["changes"][0]["spatial_parameters"]["before"]["height_m"],
        6.
    );
    assert_eq!(
        p["result"]["changes"][0]["spatial_parameters"]["after"]["height_m"],
        11.25
    );
    assert_eq!(e.project, before);
    let preview = p["result"]["preview_id"].as_str().unwrap().to_owned();
    service.cancel(
        &e,
        Cancel {
            target: target.clone(),
            preview_id: preview.clone(),
        },
    );
    assert_eq!(
        service.commit(
            &mut e,
            Commit {
                target: target.clone(),
                preview_id: preview,
                request_id: "cancelled".into()
            }
        )["error"]["code"],
        "PREVIEW_NOT_FOUND"
    );
    let p = service.prepare_native(
        &e,
        PrepareNative {
            target: target.clone(),
            expected_revision: e.revision,
            expected_context_revision: None,
            change: change(),
        },
    );
    let result = service.commit(
        &mut e,
        Commit {
            target: target.clone(),
            preview_id: p["result"]["preview_id"].as_str().unwrap().into(),
            request_id: "spatial-original".into(),
        },
    );
    assert_eq!(result["result"]["status"], "committed");
    let op = || Operation {
        target: target.clone(),
        request_id: "spatial-original".into(),
        original_target: None,
    };
    assert_eq!(
        result["result"]["receipt"],
        service.operation(&e, op())["result"]["receipt"]
    );
    e.apply(ModelCommand::MoveElements {
        ids: vec![id],
        offset: Point::new(2., -3.),
    })
    .unwrap();
    let manual = e.project.clone();
    assert_eq!(service.undo(&mut e, op())["error"]["code"], "UNDO_CONFLICT");
    assert_eq!(e.project, manual);
}

#[test]
#[ignore = "local project read-only input; requires OPENARCHI_SPATIAL_PROJECT"]
fn protected_project_partial_edit_roundtrip_preserves_every_other_field() {
    let input = std::path::PathBuf::from(
        std::env::var_os("OPENARCHI_SPATIAL_PROJECT").expect("explicit input"),
    );
    let mut e = Editor::from_stored_document(&input).unwrap();
    let before = e.project.clone();
    let mut edits = vec![];
    let editable: std::collections::HashSet<_> = before
        .elements
        .iter()
        .filter(|item| {
            !e.locked_element(item.id)
                && item.design_option == before.plan_options.active_design_option
        })
        .map(|item| item.id)
        .collect();
    let mut expected = before.clone();
    for item in &mut expected.elements {
        if !editable.contains(&item.id) {
            continue;
        }
        let patch = match &item.shape {
            Shape::ConceptMass { spec } => SpatialPatch::ConceptMass {
                height: Some((spec.envelope_height() + 0.375).min(99.)),
                bottom_offset: None,
                name: None,
                footprint: None,
            },
            Shape::Zone { spec } => SpatialPatch::Zone {
                height: Some((spec.height + 0.375).min(99.)),
                bottom_offset: None,
                name: None,
                purpose: None,
            },
            _ => continue,
        };
        let id = item.id;
        *item = patch.updated(item).unwrap();
        edits.push(json!({"operation":"patch_spatial","target":{"kind":"existing","value":id},"patch":patch}));
    }
    assert!(!edits.is_empty(), "project has no spatial objects");
    let p = prepare(&e, edits).unwrap();
    assert_eq!(e.project, before);
    e.commit_change("protected-spatial-project", &p).unwrap();
    assert_eq!(e.project.elements, expected.elements);
    let mut restored = e.project.clone();
    restored.elements = before.elements.clone();
    assert!(restored.same_model_state(&before));
    let project: Project =
        serde_json::from_slice(&serde_json::to_vec(&e.project).unwrap()).unwrap();
    project.validate().unwrap();
    assert_eq!(project, e.project);
    e.undo();
    assert_eq!(e.project, before);
}

#[test]
fn pure_viewport_checkpoint_does_not_invalidate_preview_or_safe_undo() {
    use openarchi_core::{
        automation::ReadService,
        automation_change::{ChangeService, Commit, Operation, PrepareNative},
        trace_document::TraceViewport,
    };
    let mut e = source();
    let id = e.project.elements[0].id;
    let journal = std::env::temp_dir().join(format!(
        "oa-spatial-viewport-{}",
        openarchi_core::storage::new_document_identity()
    ));
    let mut service =
        ChangeService::new("viewport-spatial".into(), true).with_journal_directory(journal.clone());
    let target = ReadService::new("viewport-spatial".into()).target(&e);
    let b: NativeBatch = serde_json::from_value(
        json!({"version":1,"edits":[patch(id,json!({"type":"concept_mass","height":12.}))]}),
    )
    .unwrap();
    let p = service.prepare_native(
        &e,
        PrepareNative {
            target: target.clone(),
            expected_revision: 0,
            expected_context_revision: None,
            change: b,
        },
    );
    let viewport = Some(TraceViewport {
        center: Point::new(54000., -62000.),
        scale: 7.125,
    });
    e.project.trace.viewport = viewport;
    let result = service.commit(
        &mut e,
        Commit {
            target: target.clone(),
            preview_id: p["result"]["preview_id"].as_str().unwrap().into(),
            request_id: "viewport-patch".into(),
        },
    );
    assert_eq!(result["result"]["status"], "committed", "{result}");
    assert_eq!(
        e.project.trace.viewport, viewport,
        "commit must retain later camera checkpoint"
    );
    let later = Some(TraceViewport {
        center: Point::new(-41000., 33000.),
        scale: 11.,
    });
    e.project.trace.viewport = later;
    let operation = || Operation {
        target: target.clone(),
        request_id: "viewport-patch".into(),
        original_target: None,
    };
    let status = service.operation(&e, operation());
    assert_eq!(status["result"]["current_effect"], "AfterImage", "{status}");
    // Confirmed Trace settings still conflict, even without a revision advance.
    let plan_visible = e.project.trace.plan_visible;
    e.project.trace.plan_visible = !plan_visible;
    assert_eq!(
        service.undo(&mut e, operation())["error"]["code"],
        "UNDO_CONFLICT"
    );
    e.project.trace.plan_visible = plan_visible;
    let undo = service.undo(&mut e, operation());
    assert_eq!(undo["result"]["status"], "undone", "{undo}");
    assert_eq!(e.project.trace.viewport, later);
    e.redo();
    assert_eq!(e.project.trace.viewport, later);
    let mut expected = e.project.clone();
    expected.trace.viewport = viewport;
    assert!(e.project.same_model_state(&expected));
    expected.trace.plan_visible = !expected.trace.plan_visible;
    assert!(
        !e.project.same_model_state(&expected),
        "only viewport pose may be ignored"
    );
    expected = e.project.clone();
    expected.elements[0].name = "manual edit".into();
    assert!(!e.project.same_model_state(&expected));
    expected = e.project.clone();
    expected.trace.viewport.as_mut().unwrap().scale = 0.;
    assert!(
        !e.project.same_model_state(&expected),
        "invalid pose is never ignored"
    );
    drop(service);
    std::fs::remove_dir_all(journal).unwrap();
}

#[test]
fn header_transaction_undo_redo_retains_later_pure_navigation() {
    use openarchi_core::trace_document::TraceViewport;
    let mut e = source();
    let id = e.project.elements[0].id;
    let p = e
        .prepare_change(
            0,
            vec![
                ModelCommand::PatchSpatialElement {
                    id,
                    patch: SpatialPatch::ConceptMass {
                        height: Some(9.),
                        bottom_offset: None,
                        name: None,
                        footprint: None,
                    },
                },
                ModelCommand::SetStoryElevation {
                    story: 0,
                    elevation: 2.5,
                },
            ],
        )
        .unwrap();
    let pose = Some(TraceViewport {
        center: Point::new(1., 7.),
        scale: 12.,
    });
    e.project.trace.viewport = pose;
    e.commit_change("header-spatial", &p).unwrap();
    let later = Some(TraceViewport {
        center: Point::new(5., -3.),
        scale: 2.5,
    });
    e.project.trace.viewport = later;
    e.undo();
    assert_eq!(e.project.trace.viewport, later);
    assert_eq!(e.project.elevation(0), 0.);
    e.redo();
    assert_eq!(e.project.trace.viewport, later);
    assert_eq!(e.project.elevation(0), 2.5);
}

#[test]
fn concept_mass_create_supports_parallel_outline_arcs() {
    let mut e = Editor::new(Project::default());
    let before = e.project.clone();
    let ring = json!([
        {"x":0.,"y":0.},
        {"x":8.,"y":0.},
        {"x":8.,"y":6.},
        {"x":0.,"y":6.}
    ]);
    let b: NativeBatch = serde_json::from_value(json!({
        "version":1,
        "creates":[{
            "name":"curved-mass",
            "story":0,
            "layer":1,
            "material":"plaster",
            "geometry":{"type":"concept_mass","outline":ring,
                "arcs":[{"radius":5.,"clockwise":false,"large_arc":false},null,null,null],
                "height":6.,"bottom_offset":0.5}
        }]
    }))
    .unwrap();
    let p = e
        .prepare_batch_change(e.revision, &b.lower(&e).unwrap())
        .unwrap();
    e.commit_change("curved-mass-create", &p).unwrap();
    let element = e.project.elements.last().unwrap().clone();
    let Shape::ConceptMass { spec } = &element.shape else {
        panic!()
    };
    let arc = spec.arcs[0].expect("first segment carries the authored arc");
    assert!((arc.radius - 5.).abs() < 1e-9);
    assert_eq!(spec.outline.len(), 4);
    // Independent geometry re-read agrees with the authored footprint.
    let derived = openarchi_core::concept_mass::derive(&element, 0.).unwrap();
    assert!((derived.plan_area_m2 - spec.area()).abs() < 1e-6);
    // The curved envelope persists and reloads unchanged.
    assert_eq!(
        openarchi_core::model::ModelAdapter::import(
            &openarchi_core::storage::JsonAdapter,
            &openarchi_core::model::ModelAdapter::export(
                &openarchi_core::storage::JsonAdapter,
                &e.project
            )
            .unwrap()
        )
        .unwrap(),
        e.project
    );
    e.undo();
    assert_eq!(e.project, before);
    // Arc metadata must be empty or parallel to the outline; radii positive.
    for invalid in [
        json!({"type":"concept_mass","outline":ring,
            "arcs":[{"radius":5.,"clockwise":false,"large_arc":false}],"height":6.}),
        json!({"type":"concept_mass","outline":ring,
            "arcs":[{"radius":-1.,"clockwise":false,"large_arc":false},null,null,null],
            "height":6.}),
        json!({"type":"concept_mass","outline":ring,
            "arcs":[{"radius":0.,"clockwise":false,"large_arc":false},null,null,null],
            "height":6.}),
    ] {
        let b: NativeBatch = serde_json::from_value(json!({
            "version":1,
            "creates":[{"name":"bad","story":0,"layer":1,"material":"plaster","geometry":invalid}]
        }))
        .unwrap();
        assert!(b.lower(&e).is_err());
    }
    assert_eq!(e.project, before);
}

#[test]
fn spatial_patch_footprint_edits_commit_undo_and_reject_invalid() {
    let mut e = source();
    let before = e.project.clone();
    let mass = before.elements[0].id;
    let straight = json!({"type":"concept_mass","footprint":{"kind":"curve_edge","index":0,"through":{"x":-8.,"y":1.5}}});
    let p = prepare(&e, vec![patch(mass, straight)]).unwrap();
    e.commit_change("footprint-curve", &p).unwrap();
    let curved = e.project.clone();
    let Shape::ConceptMass { spec } = &curved.elements[0].shape else {
        panic!()
    };
    let arc = spec.arcs[0].expect("edge 0 curved");
    assert!(arc.radius.is_finite() && arc.radius > 0.);
    // A footprint-only patch leaves envelope, holes and identity untouched.
    let Shape::ConceptMass { spec: old } = &before.elements[0].shape else {
        panic!()
    };
    assert_eq!(spec.height, old.height);
    assert_eq!(spec.bottom_offset, old.bottom_offset);
    assert_eq!(spec.holes, old.holes);
    let derived = openarchi_core::concept_mass::derive(&curved.elements[0], 0.).unwrap();
    assert!((derived.plan_area_m2 - spec.area()).abs() < 1e-6);
    e.undo();
    assert_eq!(e.project, before);
    e.redo();
    assert_eq!(e.project, curved);
    // Footprint edits compose with explicit envelope overrides.
    let p = prepare(
        &e,
        vec![patch(
            mass,
            json!({"type":"concept_mass","height":9.,"footprint":{"kind":"curve_edge","index":2,"through":{"x":-8.,"y":10.5}}}),
        )],
    )
    .unwrap();
    e.commit_change("footprint-envelope", &p).unwrap();
    let Shape::ConceptMass { spec } = &e.project.elements[0].shape else {
        panic!()
    };
    assert!(spec.arcs[0].is_some() && spec.arcs[2].is_some());
    assert!((spec.height - 9.).abs() < 1e-9);
    e.undo();
    assert_eq!(e.project, curved);
    // Invalid or no-op footprint edits reject the whole batch atomically.
    // Edge 1 stays straight throughout, so no-op/rejection probes target it.
    for invalid in [
        json!({"type":"concept_mass","footprint":{"kind":"curve_edge","index":99,"through":{"x":-4.,"y":6.}}}),
        json!({"type":"concept_mass","footprint":{"kind":"fillet","index":1,"radius_m":0.}}),
        json!({"type":"concept_mass","footprint":{"kind":"insert_arc_node","index":1,"anchor":{"x":-4.,"y":6.}}}),
        json!({"type":"concept_mass","footprint":{"kind":"curve_edge","index":1,"through":{"x":-4.,"y":6.}}}),
        json!({"type":"concept_mass","footprint":{"kind":"offset_edge","index":1,"anchor":{"x":-4.,"y":6.},"point":{"x":-4.,"y":6.}}}),
        json!({"type":"concept_mass","footprint":{"kind":"move_node","index":1,"point":{"x":-4.,"y":3.}}}),
    ] {
        assert!(prepare(&e, vec![patch(mass, invalid)]).is_err());
        assert_eq!(e.project, curved);
    }
}

#[test]
fn footprint_edits_match_palette_deformation_and_polyhedron_rules() {
    use openarchi_core::concept_mass::{deformation::VertexOffsets, surface};
    // Deformed masses keep per-node offsets: interpolated inserts and remapped
    // edge offsets succeed, corner/ring-wide edits reject like the palettes.
    let mut e = source();
    let original = e.project.elements[0].clone();
    let Shape::ConceptMass { spec } = &mut e.project.elements[0].shape else {
        panic!()
    };
    spec.deformation = vec![VertexOffsets::default(); 8];
    spec.deformation[0].upper = [0.25, 0.1, 1.25];
    spec.validate().unwrap();
    let id = original.id;
    let deformed = e.project.clone();
    let Shape::ConceptMass {
        spec: deformed_spec,
    } = &deformed.elements[0].shape
    else {
        panic!()
    };
    let before_points =
        openarchi_core::concept_mass::deformation::control_points(deformed_spec, 0.);
    let p = prepare(
        &e,
        vec![patch(
            id,
            json!({"type":"concept_mass","footprint":{"kind":"offset_edge","index":1,"anchor":{"x":-4.,"y":6.},"point":{"x":-4.5,"y":6.}}}),
        )],
    )
    .unwrap();
    e.commit_change("deformed-offset", &p).unwrap();
    let Shape::ConceptMass { spec } = &e.project.elements[0].shape else {
        panic!()
    };
    // Per-node offsets survive the edge move through the origin remap: the
    // untouched node 0 keeps its absolute upper control point (normalize
    // re-bases stored offsets against the authored envelope, not the gesture).
    assert_eq!(spec.deformation.len(), 8);
    let after_points = openarchi_core::concept_mass::deformation::control_points(spec, 0.);
    assert_eq!(after_points.len(), before_points.len());
    assert!((after_points[0][1][2] - before_points[0][1][2]).abs() < 1e-9);
    assert!((after_points[0][1][0] - before_points[0][1][0]).abs() < 1e-9);
    assert!((spec.outline[1].x - (-4.5)).abs() < 1e-9);
    e.undo();
    assert_eq!(e.project, deformed);
    for invalid in [
        json!({"kind":"fillet","index":1,"radius_m":0.5}),
        json!({"kind":"chamfer","index":1,"radius_m":0.5}),
    ] {
        assert!(
            prepare(
                &e,
                vec![patch(
                    id,
                    json!({"type":"concept_mass","footprint":invalid})
                )]
            )
            .is_err()
        );
        assert_eq!(e.project, deformed);
        assert!(e.undo.is_empty());
    }
    // Polyhedral masses keep envelope-only support; contour edits all reject.
    let mut e = source();
    let original = e.project.elements[0].clone();
    let Shape::ConceptMass { spec } = &mut e.project.elements[0].shape else {
        panic!()
    };
    spec.polyhedron = Some(surface::promote(&original).unwrap());
    spec.validate().unwrap();
    let id = original.id;
    let poly = e.project.clone();
    for invalid in [
        json!({"kind":"curve_edge","index":0,"through":{"x":-8.,"y":1.5}}),
        json!({"kind":"insert_node","index":0,"point":{"x":-8.,"y":3.}}),
        json!({"kind":"offset_edge","index":0,"anchor":{"x":-8.,"y":3.},"point":{"x":-8.,"y":2.}}),
    ] {
        assert!(
            prepare(
                &e,
                vec![patch(
                    id,
                    json!({"type":"concept_mass","footprint":invalid})
                )]
            )
            .is_err()
        );
        assert_eq!(e.project, poly);
        assert!(e.undo.is_empty());
    }
    let p = prepare(
        &e,
        vec![patch(id, json!({"type":"concept_mass","height":8.25}))],
    )
    .unwrap();
    e.commit_change("poly-envelope-only", &p).unwrap();
    assert!(!e.undo.is_empty());
}

#[test]
fn footprint_capability_and_describe_contracts_stay_discoverable() {
    let mut e = source();
    let caps = openarchi_core::spatial_edit::capabilities(&e.project.elements[0]);
    assert_eq!(caps["fields"][3], "footprint");
    assert_eq!(caps["footprint_kinds"].as_array().unwrap().len(), 9);
    let d = openarchi_core::automation_registry::describe("concept_mass").unwrap();
    assert!(
        d["concept_mass_semantics"]["boundary"]
            .as_str()
            .unwrap()
            .contains("arcs")
    );
    assert!(
        d["unsupported"]
            .as_str()
            .unwrap()
            .contains("parallel arcs array")
    );
    let patch = openarchi_core::automation_registry::describe("patch_spatial").unwrap();
    assert!(
        patch["semantics"]
            .as_str()
            .unwrap()
            .contains("footprint replaces the outline")
    );
}

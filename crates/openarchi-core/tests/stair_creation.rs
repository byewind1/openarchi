use openarchi_core::{
    editor::{Editor, Tool},
    model::{Material, Point, Project},
    stairs::StairSpec,
    storage,
    view_settings::RenovationStatus,
};

fn spec() -> StairSpec {
    StairSpec {
        start: Point::new(2., -1.),
        end: Point::new(5., 3.),
        width: 1.25,
        total_rise: 3.4,
        risers: 20,
        ..Default::default()
    }
}
#[test]
fn typed_and_pointer_stair_creation_match_full_legacy_element_and_history() {
    let mut api = Editor::new(Project::default());
    api.material = Material::Concrete;
    api.wall_renovation = RenovationStatus::New;
    let before = api.project.clone();
    let candidate = api.stair_creation_candidate(spec()).unwrap();
    assert_eq!(api.project, before);
    assert_eq!(api.revision, 0);
    assert!(api.undo.is_empty());
    let id = api.place_stair(spec()).unwrap();
    assert_eq!(api.project.elements[0], candidate);
    let mut legacy = before.clone();
    legacy.add_with_status(
        0,
        Material::Concrete,
        openarchi_core::model::Shape::Stair { spec: spec() },
        RenovationStatus::New,
    );
    assert_eq!(api.project, legacy);
    let mut pointer = Editor::new(before.clone());
    pointer.material = api.material;
    pointer.wall_renovation = api.wall_renovation;
    pointer.stair_spec = spec();
    pointer.set_tool(Tool::Stair);
    pointer.click(spec().start, 0.01);
    assert_eq!(pointer.project, before);
    pointer.click(spec().end, 0.01);
    assert_eq!(pointer.project, api.project);
    assert_eq!(pointer.selected, Some(id));
    assert!(pointer.anchor.is_none());
    assert_eq!(api.undo.len(), 1);
    assert_eq!(pointer.undo.len(), 1);
    let created = api.project.clone();
    api.undo();
    assert_eq!(api.project, before);
    api.redo();
    assert_eq!(api.project, created);
    let path = std::env::temp_dir().join(format!("oa-stair-typed-{}.json", std::process::id()));
    storage::save(&created, &path).unwrap();
    assert_eq!(storage::load(&path).unwrap(), created);
    std::fs::remove_file(path).unwrap();
}
#[test]
fn stair_candidate_and_failures_preserve_real_redo_identity_and_pointer_anchor() {
    let mut e = Editor::new(Project::default());
    e.place_stair(spec()).unwrap();
    let created = e.project.clone();
    e.undo();
    let before = e.project.clone();
    let revision = e.revision;
    let mut invalid = spec();
    invalid.width = f64::NAN;
    assert!(e.stair_creation_candidate(invalid.clone()).is_err());
    assert!(e.place_stair(invalid).is_err());
    assert_eq!(e.project, before);
    assert_eq!(e.revision, revision);
    assert!(e.undo.is_empty());
    e.project.next_id = u64::MAX;
    let exhausted = e.project.clone();
    assert!(e.place_stair(spec()).is_err());
    assert_eq!(e.project, exhausted);
    e.project.next_id = before.next_id;
    e.set_tool(Tool::Stair);
    e.click(spec().start, 0.01);
    e.stair_spec.width = 0.;
    e.click(spec().end, 0.01);
    assert_eq!(e.anchor, Some(spec().start));
    assert_eq!(e.project, before);
    assert!(e.undo.is_empty());
    e.redo();
    assert_eq!(e.project, created);
}

#[test]
fn public_stair_geometry_rejects_finite_endpoints_with_overflowing_run() {
    for (start, end) in [
        (Point::new(-f64::MAX, 0.), Point::new(f64::MAX, 0.)),
        (Point::new(0., -f64::MAX), Point::new(0., f64::MAX)),
        (Point::new(0., 0.), Point::new(f64::MAX, f64::MAX)),
    ] {
        assert!(start.finite() && end.finite());
        let bad = StairSpec {
            start,
            end,
            ..spec()
        };
        assert!(
            bad.validate().is_err(),
            "unrepresentable run accepted: {start:?} {end:?}"
        );
        assert!(openarchi_core::stairs::generate(&bad, 0.).is_err());
    }
    let good = spec();
    let geometry = openarchi_core::stairs::generate(&good, -3.2).unwrap();
    assert!(geometry.triangles.iter().flatten().all(|p| p.is_finite()));
    assert_eq!(geometry.tread_lines.len(), good.risers as usize);
}

#[test]
fn negative_bottom_offset_stair_derives_clips_and_validates() {
    use openarchi_core::stairs::StairKind;

    let story_base = 3.2;
    let straight = StairSpec {
        start: Point::new(0.0, 0.0),
        end: Point::new(4.8, 0.0),
        width: 1.1,
        total_rise: 1.6,
        risers: 10,
        slab_thickness: 0.10,
        handrail_height: 1.0,
        kind: StairKind::Straight,
        bottom_offset: -1.6,
    };
    let run = straight.start.distance(straight.end);
    let soffit_drop = straight.slab_thickness * run.hypot(straight.total_rise) / run;
    let snap = openarchi_core::stair_geometry::snapshot(&straight, story_base).unwrap();
    assert!((snap.effective_base() - 1.6).abs() < 1e-9);
    assert!((snap.body_bounds[0].z - (1.6 - soffit_drop)).abs() < 1e-9);
    assert!((snap.body_bounds[1].z - 3.2).abs() < 1e-9);
    assert!(
        snap.source
            .handrails
            .iter()
            .flatten()
            .all(|p| p.z >= 1.6 + straight.handrail_height - 1e-9
                && p.z <= 3.2 + straight.handrail_height + 1e-9)
    );
    let clipped = snap.clipped(None, Some((2.0, 2.8))).unwrap();
    assert!(!clipped.mesh.triangles.is_empty());
    let bounds = clipped.body_bounds.unwrap();
    assert!(bounds[0].z >= 2.0 - 1e-5 && bounds[1].z <= 2.8 + 1e-5);

    let turn = StairSpec {
        start: Point::new(0.0, 0.0),
        end: Point::new(3.2, 3.8),
        width: 1.1,
        total_rise: 1.6,
        risers: 10,
        slab_thickness: 0.10,
        handrail_height: 1.0,
        kind: StairKind::UTurn,
        bottom_offset: -1.6,
    };
    let turn_snap = openarchi_core::stair_geometry::snapshot(&turn, story_base).unwrap();
    assert!((turn_snap.effective_base() - 1.6).abs() < 1e-9);
    assert!((turn_snap.body_bounds[0].z - 1.6).abs() < 1e-9);
    assert!((turn_snap.body_bounds[1].z - 3.2).abs() < 1e-9);

    for bad_offset in [-150.0, 101.0, f64::NAN] {
        let bad = StairSpec {
            bottom_offset: bad_offset,
            ..straight.clone()
        };
        assert!(
            bad.validate().is_err(),
            "invalid bottom_offset={bad_offset} must fail"
        );
    }
}

#[test]
fn bottom_offset_stair_audit_storage_compat_and_registry_lowering() {
    use openarchi_core::{
        automation_registry::NativeBatch,
        model::Shape,
        model_audit::{AuditProfile, Request, audit},
        storage::{JsonFileStorage, ProjectStorage},
    };

    let audit_project = |project: &Project| {
        let req = Request {
            target: openarchi_core::automation::Target {
                instance_id: "test".into(),
                project_id: "a".repeat(64),
                document_session_id: 1,
            },
            expected_revision: 0,
            story: None,
            max_findings: None,
            highlight_findings: false,
            profile: Some(AuditProfile::Core),
        };
        audit(project, &req).unwrap()
    };

    // 1. Suspended from Story 1 (3.2 m) down to ground (0.0 m): clean.
    let mut to_ground = Project::default();
    to_ground.add(
        1,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec {
                bottom_offset: -3.2,
                total_rise: 3.2,
                ..Default::default()
            },
        },
    );
    let report = audit_project(&to_ground);
    assert_eq!(report["status"], "ok", "{report}");

    // 2. Split-level stair on Story 1 (3.2 + (-1.6) = 1.6 m) landing on slab at top 1.6 m: clean.
    let mut supported = Project::default();
    supported.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0.0, 0.0),
            max: Point::new(6.0, 3.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    supported.elements[0].slab_contour = Some(openarchi_core::model::SlabContour {
        points: vec![
            Point::new(0.0, 0.0),
            Point::new(6.0, 0.0),
            Point::new(6.0, 3.0),
            Point::new(0.0, 3.0),
        ],
        elevation: 1.6,
        ..Default::default()
    });
    supported.add(
        1,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec {
                bottom_offset: -1.6,
                total_rise: 1.6,
                ..Default::default()
            },
        },
    );
    let report = audit_project(&supported);
    assert_eq!(report["status"], "ok", "{report}");

    // 3. Same split-level stair with no landing slab: no BELOW_STORY_BASE, yes FLOATING_ELEMENT.
    let mut floating = Project::default();
    floating.add(
        1,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec {
                bottom_offset: -1.6,
                total_rise: 1.6,
                ..Default::default()
            },
        },
    );
    let report = audit_project(&floating);
    assert!(
        report["summary"]["by_code"]
            .get("BELOW_STORY_BASE")
            .is_none(),
        "{report}"
    );
    assert_eq!(
        report["summary"]["by_code"]["FLOATING_ELEMENT"], 1,
        "{report}"
    );

    // 4. Positive bottom_offset (+0.5 m) above Story 1 slab (3.2 m): FLOATING_ELEMENT gap ~ 0.5 m.
    let mut raised = Project::default();
    raised.add(
        1,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(-1.0, -1.0),
            max: Point::new(6.0, 3.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    raised.add(
        1,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec {
                bottom_offset: 0.5,
                total_rise: 2.7,
                ..Default::default()
            },
        },
    );
    let report = audit_project(&raised);
    let findings = report["findings"].as_array().unwrap();
    let float = findings
        .iter()
        .find(|f| f["code"] == "FLOATING_ELEMENT")
        .expect("raised stair must report FLOATING_ELEMENT");
    assert!(
        (float["measured_value"].as_f64().unwrap() - 0.5).abs() < 1e-3,
        "{report}"
    );

    // 5. ProjectStorage lossless save/reopen (schema v66) + legacy omit compatibility.
    let path = std::env::temp_dir().join(format!(
        "oa-stair-bottom-offset-{}.json",
        std::process::id()
    ));
    let store = JsonFileStorage;
    let doc_id = openarchi_core::storage::new_document_identity();
    store.save_document(&floating, &path, &doc_id).unwrap();
    let raw: serde_json::Value = openarchi_core::storage::load_json_value(&path).unwrap();
    assert_eq!(raw["schema_version"], 66);
    let stair_json = &raw["elements"][0]["shape"];
    assert!(
        stair_json["spec"]["bottom_offset"] == -1.6
            || stair_json["Stair"]["spec"]["bottom_offset"] == -1.6,
        "unexpected shape JSON: {stair_json}"
    );
    let (reopened, _, _) = store.load_document(&path).unwrap();
    assert_eq!(reopened, floating);
    let _ = std::fs::remove_file(&path);

    let legacy_json = serde_json::json!({
        "start": {"x": 0.0, "y": 0.0},
        "end": {"x": 4.8, "y": 0.0},
        "width": 1.1,
        "total_rise": 3.2,
        "risers": 18,
        "slab_thickness": 0.1,
        "handrail_height": 1.0
    });
    let legacy: StairSpec = serde_json::from_value(legacy_json).unwrap();
    assert_eq!(legacy.bottom_offset, 0.0);
    let reserialized = serde_json::to_value(&legacy).unwrap();
    assert!(
        reserialized.get("bottom_offset").is_none(),
        "default bottom_offset=0.0 must be omitted on serialization: {reserialized}"
    );

    // 6. NativeBatch lowering carries bottom_offset through automation_registry.
    let batch: NativeBatch = serde_json::from_value(serde_json::json!({
        "version": 1,
        "creates": [{
            "name": "suspended_stair",
            "story": 1,
            "layer": 1,
            "material": "Concrete",
            "geometry": {
                "type": "stair",
                "start": {"x": 0.0, "y": 0.0},
                "end": {"x": 4.8, "y": 0.0},
                "width": 1.1,
                "total_rise": 1.6,
                "risers": 10,
                "slab_thickness": 0.1,
                "handrail_height": 1.0,
                "bottom_offset": -1.6
            }
        }]
    }))
    .unwrap();
    let editor = Editor::new(Project::default());
    let lowered = batch.lower(&editor).unwrap();
    match &lowered.creates[0].template.element.shape {
        Shape::Stair { spec } => assert_eq!(spec.bottom_offset, -1.6),
        other => panic!("expected Stair, got {other:?}"),
    }
}

#[test]
fn slab_thickness_errors_include_measured_value_range_and_fix_hint() {
    use openarchi_core::{automation_registry::NativeBatch, model::Shape};

    for (thickness, expected_measured, expected_hint) in [
        (6.5, "6.500", "reduce thickness"),
        (0.002, "0.002", "increase thickness"),
        (f64::NAN, "NaN", "finite"),
    ] {
        // Project::validate()
        let mut project = Project::default();
        project.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(0.0, 0.0),
                max: Point::new(4.0, 4.0),
                thickness,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        let err = project.validate().unwrap_err();
        assert!(err.contains(expected_measured), "{err}");
        assert!(err.contains("[0.01, 5.00]"), "{err}");
        assert!(err.contains(expected_hint), "{err}");

        // Editor::slab_creation_candidate()
        let mut editor = Editor::new(Project::default());
        editor.thickness = thickness;
        let err = editor
            .slab_creation_candidate(openarchi_core::model::SlabContour {
                points: vec![
                    Point::new(0.0, 0.0),
                    Point::new(4.0, 0.0),
                    Point::new(4.0, 4.0),
                    Point::new(0.0, 4.0),
                ],
                ..Default::default()
            })
            .unwrap_err();
        assert!(err.contains(expected_measured), "{err}");
        assert!(err.contains("[0.01, 5.00]"), "{err}");
        assert!(err.contains(expected_hint), "{err}");

        // NativeBatch lowering (skip NaN for JSON)
        if thickness.is_finite() {
            let batch: NativeBatch = serde_json::from_value(serde_json::json!({
                "version": 1,
                "creates": [{
                    "name": "bad_slab",
                    "story": 0,
                    "layer": 1,
                    "material": "Concrete",
                    "geometry": {
                        "type": "slab",
                        "outline": [{"x": 0.0, "y": 0.0}, {"x": 4.0, "y": 0.0}, {"x": 4.0, "y": 4.0}, {"x": 0.0, "y": 4.0}],
                        "thickness": thickness
                    }
                }]
            }))
            .unwrap();
            let err = batch.lower(&Editor::new(Project::default())).unwrap_err();
            assert!(err.contains(expected_measured), "{err}");
            assert!(err.contains("[0.01, 5.00]"), "{err}");
            assert!(err.contains(expected_hint), "{err}");
        }
    }
}

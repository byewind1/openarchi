use openarchi_core::{
    application_host::{ApplicationHost, HostCommand},
    cad_edit::{self, CadAction, CadEdit, CadEditContext},
    cad_reference::{self as cad, Transform},
    command::ModelCommand,
    drawings::DrawingDocument,
    editor::Editor,
    model::{Point, Project},
    storage,
};
use std::{fs, path::PathBuf};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("oa-cad-edit-{}", storage::new_document_identity()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn project(&self) -> Project {
        let path = self.0.join("reference.dxf");
        fs::write(&path, "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n5\nA\n8\nSurvey\n10\n50000\n20\n70000\n11\n52000\n21\n70000\n0\nENDSEC\n0\nEOF\n").unwrap();
        let source = cad::prepare(&path, None, &self.0.join("cache")).unwrap();
        let (mut document, worksheet, _) = cad::attach(
            &DrawingDocument::default(),
            source,
            None,
            Transform {
                anchor: [50000., 70000.],
                metres_per_unit: 0.001,
                xy: Point::new(8., 9.),
                angle: 17.,
                elevation: 3.5,
            },
            true,
        )
        .unwrap();
        document.cad_underlays[0].locked = false;
        let mut project = Project {
            drawings: document,
            ..Project::default()
        };
        project.plan_options.active_worksheet = Some(worksheet);
        project
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn edit(project: &Project, action: CadAction) -> CadEdit {
    let underlay = project.drawings.cad_underlays[0].clone();
    CadEdit {
        id: underlay.id,
        expected: underlay,
        context: Some(CadEditContext {
            active_worksheet: project.plan_options.active_worksheet,
        }),
        action,
    }
}
fn close(a: Point, b: Point) {
    assert!(a.distance(b) < 1e-8, "{a:?} != {b:?}");
}

#[test]
fn move_rotate_and_scale_transform_every_native_point_about_the_declared_base() {
    let fixture = Fixture::new();
    let project = fixture.project();
    let underlay = &project.drawings.cad_underlays[0];
    let native = [[50000., 70000.], [52000., 70000.], [53123., 71234.]];
    let base = Point::new(2., 3.);
    for (action, expected) in [
        (
            CadAction::Move {
                offset: Point::new(4., -5.),
                copy: false,
            },
            0,
        ),
        (
            CadAction::Rotate {
                base,
                angle_degrees: 90.,
            },
            1,
        ),
        (CadAction::Scale { base, factor: 2.5 }, 2),
    ] {
        let request = edit(&project, action);
        let candidate = cad_edit::preview(&project, &request).unwrap().unwrap();
        for point in native {
            let old = underlay.transform.world(point);
            let transformed = match expected {
                0 => Point::new(old.x + 4., old.y - 5.),
                1 => Point::new(base.x - (old.y - base.y), base.y + old.x - base.x),
                _ => Point::new(
                    base.x + (old.x - base.x) * 2.5,
                    base.y + (old.y - base.y) * 2.5,
                ),
            };
            close(candidate.transform.world(point), transformed);
        }
        assert_eq!(candidate.transform.anchor, underlay.transform.anchor);
        assert_eq!(candidate.transform.elevation, underlay.transform.elevation);
        assert_eq!(candidate.source, underlay.source);
        assert_eq!(
            cad_edit::apply(&project, &request)
                .unwrap()
                .document
                .cad_sources,
            project.drawings.cad_sources
        );
    }
}

#[test]
fn preview_is_single_placement_and_does_not_commit_or_touch_missing_asset_paths() {
    let fixture = Fixture::new();
    let mut project = fixture.project();
    // Metadata remains valid, but every disk path is unavailable. Placement preview is pure.
    let source = &mut project.drawings.cad_sources[0];
    for blob in [&mut source.original, &mut source.dxf, &mut source.parsed] {
        blob.path = fixture.0.join("absent-asset");
    }
    project.drawings.cad_sources[0].data = None;
    let before = project.clone();
    let request = edit(
        &project,
        CadAction::Move {
            offset: Point::new(1., 2.),
            copy: false,
        },
    );
    assert!(cad_edit::preview(&project, &request).unwrap().is_some());
    assert_eq!(project, before);
}

#[test]
fn lock_visibility_scope_stale_identity_and_invalid_values_reject_without_mutation() {
    let fixture = Fixture::new();
    let project = fixture.project();
    let request = edit(
        &project,
        CadAction::Move {
            offset: Point::new(1., 2.),
            copy: false,
        },
    );
    let mut cases: Vec<(Project, CadEdit)> = Vec::new();
    let mut locked = project.clone();
    locked.drawings.cad_underlays[0].locked = true;
    cases.push((locked.clone(), edit(&locked, request.action.clone())));
    let mut hidden = project.clone();
    hidden.drawings.cad_underlays[0].visible = false;
    cases.push((hidden.clone(), edit(&hidden, request.action.clone())));
    let mut switched = project.clone();
    switched.plan_options.active_worksheet = None;
    cases.push((switched.clone(), request.clone()));
    cases.push((switched.clone(), edit(&switched, request.action.clone())));
    let mut stale = request.clone();
    stale.expected.transform.angle += 1.;
    cases.push((project.clone(), stale));
    let mut wrong = request.clone();
    wrong.id += 1;
    cases.push((project.clone(), wrong));
    for action in [
        CadAction::Move {
            offset: Point::new(f64::NAN, 0.),
            copy: false,
        },
        CadAction::Rotate {
            base: Point::new(f64::INFINITY, 0.),
            angle_degrees: 90.,
        },
        CadAction::Rotate {
            base: Point::default(),
            angle_degrees: f64::INFINITY,
        },
        CadAction::Scale {
            base: Point::default(),
            factor: 0.,
        },
        CadAction::Scale {
            base: Point::default(),
            factor: -1.,
        },
        CadAction::Scale {
            base: Point::default(),
            factor: f64::NAN,
        },
        CadAction::Scale {
            base: Point::default(),
            factor: 1e20,
        },
    ] {
        cases.push((project.clone(), edit(&project, action)));
    }
    for (candidate, request) in cases {
        let before = candidate.clone();
        assert!(
            cad_edit::apply(&candidate, &request).is_err(),
            "{:?}",
            request.action
        );
        assert_eq!(candidate, before);
    }
    for action in [
        CadAction::Delete,
        CadAction::Move {
            offset: Point::default(),
            copy: true,
        },
    ] {
        assert!(cad_edit::apply(&locked, &edit(&locked, action)).is_err());
    }
    let mut hidden_lock_edit = edit(&hidden, CadAction::SetLocked { locked: false });
    hidden_lock_edit.context = None;
    assert!(cad_edit::apply(&hidden, &hidden_lock_edit).is_ok());
}

#[test]
fn typed_host_command_is_one_undo_preserves_other_placements_and_roundtrips_assets() {
    let fixture = Fixture::new();
    let project = fixture.project();
    let mut host = ApplicationHost::new(project.clone());
    let initial = host.document.editor.project.clone();
    let mut request = edit(
        &initial,
        CadAction::Move {
            offset: Point::new(20., -10.),
            copy: true,
        },
    );
    let expected_copy = cad_edit::preview(&initial, &request).unwrap().unwrap();
    let copied_id = expected_copy.id;
    host.dispatch(
        host.context(),
        HostCommand::Apply {
            request_id: storage::new_document_identity(),
            commands: vec![ModelCommand::CadEdit {
                edit: request.clone(),
            }],
        },
    )
    .unwrap();
    assert_eq!(host.document.editor.undo.len(), 1);
    assert_eq!(
        host.document.editor.project.drawings.cad_underlays[0],
        initial.drawings.cad_underlays[0]
    );
    assert_eq!(
        host.document.editor.project.drawings.cad_underlays[1],
        expected_copy
    );
    assert_eq!(
        host.document.editor.project.drawings.cad_sources,
        initial.drawings.cad_sources
    );
    assert_eq!(host.document.editor.project.elements, initial.elements);
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, initial);
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    let copied = host.document.editor.project.clone();
    request.id = copied_id;
    request.expected = copied.drawings.cad_underlays[1].clone();
    request.action = CadAction::Rotate {
        base: Point::new(1., -3.),
        angle_degrees: 32.,
    };
    host.dispatch(
        host.context(),
        HostCommand::Apply {
            request_id: storage::new_document_identity(),
            commands: vec![ModelCommand::CadEdit { edit: request }],
        },
    )
    .unwrap();
    assert_eq!(host.document.editor.undo.len(), 2);
    assert_eq!(
        host.document.editor.project.drawings.cad_underlays[0],
        initial.drawings.cad_underlays[0]
    );
    let output = fixture.0.join("edited.json");
    storage::save(&host.document.editor.project, &output).unwrap();
    let reopened = storage::load(&output).unwrap();
    assert_eq!(
        reopened.drawings.cad_underlays,
        host.document.editor.project.drawings.cad_underlays
    );
    assert_eq!(reopened.drawings.cad_sources.len(), 1);
    assert!(reopened.drawings.cad_sources[0].data.is_some());
}

#[test]
fn delete_and_lock_changes_are_undoable_and_do_not_remove_sources_or_worksheets() {
    let fixture = Fixture::new();
    let mut editor = Editor::new(fixture.project());
    let before = editor.project.clone();
    for action in [CadAction::SetLocked { locked: true }, CadAction::Delete] {
        let request = edit(&editor.project, action);
        editor
            .apply(ModelCommand::CadEdit { edit: request })
            .unwrap();
        assert_eq!(
            editor.project.drawings.cad_sources,
            before.drawings.cad_sources
        );
        assert_eq!(
            editor.project.drawings.worksheets,
            before.drawings.worksheets
        );
        if editor.project.drawings.cad_underlays.is_empty() {
            assert_eq!(editor.project.drawings.cad_sources.len(), 1);
        } else {
            assert!(editor.project.drawings.cad_underlays[0].locked);
        }
        editor.undo();
        assert_eq!(editor.project, before);
        editor.redo();
        editor.undo();
    }
}

#[test]
fn no_op_does_not_create_undo_and_edit_payload_is_serializable() {
    let fixture = Fixture::new();
    let mut editor = Editor::new(fixture.project());
    for action in [
        CadAction::Move {
            offset: Point::default(),
            copy: false,
        },
        CadAction::Rotate {
            base: Point::new(1e12, 1e12),
            angle_degrees: 0.,
        },
        CadAction::Scale {
            base: Point::new(1e12, 1e12),
            factor: 1.,
        },
        CadAction::SetLocked { locked: false },
    ] {
        let request = edit(&editor.project, action);
        let encoded = serde_json::to_vec(&request).unwrap();
        assert_eq!(
            serde_json::from_slice::<CadEdit>(&encoded).unwrap(),
            request
        );
        editor
            .apply(ModelCommand::CadEdit { edit: request })
            .unwrap();
        assert!(editor.undo.is_empty());
    }
}

#[test]
fn frame_edit_is_pure_atomic_undoable_and_version_41_portable() {
    use openarchi_core::{cad_frame::CadFrame, model::ModelAdapter, storage::JsonAdapter};
    let fixture = Fixture::new();
    let initial = fixture.project();
    let mut editor = Editor::new(initial.clone());
    let frame = CadFrame::rectangle([50500., 69500., 51500., 70500.]);
    let request = edit(
        &initial,
        CadAction::SetFrame {
            frame: Some(frame.clone()),
        },
    );
    let candidate = cad_edit::preview(&initial, &request).unwrap().unwrap();
    assert_eq!(
        candidate.transform,
        initial.drawings.cad_underlays[0].transform
    );
    assert_eq!(initial.drawings.cad_underlays[0].frame, None);
    editor
        .apply(ModelCommand::CadEdit { edit: request })
        .unwrap();
    assert_eq!(editor.undo.len(), 1);
    assert_eq!(
        editor.project.drawings.cad_sources,
        initial.drawings.cad_sources
    );
    let source = &editor.project.drawings.cad_sources[0];
    let underlay = &editor.project.drawings.cad_underlays[0];
    let segments: Vec<_> = underlay
        .model_segments(source.data.as_ref().unwrap())
        .collect();
    assert_eq!(segments.len(), 1);
    close(
        Point::new(segments[0][0].x, segments[0][0].y),
        underlay.transform.world([50500., 70000.]),
    );
    close(
        Point::new(segments[0][1].x, segments[0][1].y),
        underlay.transform.world([51500., 70000.]),
    );
    assert!(
        cad::snap_underlay(
            source.data.as_ref().unwrap(),
            underlay,
            &underlay.transform,
            underlay.transform.world([50000., 70000.]),
            0.1
        )
        .is_none()
    );
    editor.undo();
    assert_eq!(editor.project, initial);
    editor.redo();
    let path = fixture.0.join("framed.json");
    storage::save(&editor.project, &path).unwrap();
    let bytes = fs::read(&path).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["schema_version"], 41);
    let reopened = storage::load(&path).unwrap();
    assert_eq!(
        reopened.drawings.cad_underlays,
        editor.project.drawings.cad_underlays
    );
    for version in [2, 35, 36, 39, 40] {
        json["schema_version"] = version.into();
        assert!(
            JsonAdapter
                .import(&serde_json::to_vec(&json).unwrap())
                .is_err(),
            "accepted version {version}"
        );
    }
    let reset = edit(&editor.project, CadAction::SetFrame { frame: None });
    editor.apply(ModelCommand::CadEdit { edit: reset }).unwrap();
    assert_eq!(editor.project.drawings.cad_underlays[0].frame, None);
    let uncropped = JsonAdapter.export(&editor.project).unwrap();
    assert_ne!(
        serde_json::from_slice::<serde_json::Value>(&uncropped).unwrap()["schema_version"],
        41
    );
    editor.undo();
    assert_eq!(editor.project.drawings.cad_underlays[0].frame, Some(frame));
}

#[test]
fn frame_edits_obey_lock_scope_and_stale_guards_and_copy_retains_native_frame() {
    use openarchi_core::cad_frame::CadFrame;
    let fixture = Fixture::new();
    let initial = fixture.project();
    let frame = CadFrame::rectangle([50000., 70000., 51000., 71000.]);
    let request = edit(
        &initial,
        CadAction::SetFrame {
            frame: Some(frame.clone()),
        },
    );
    let mut locked = initial.clone();
    locked.drawings.cad_underlays[0].locked = true;
    let locked_request = edit(&locked, request.action.clone());
    assert!(cad_edit::preview(&locked, &locked_request).is_err());
    let mut hidden = initial.clone();
    hidden.drawings.cad_underlays[0].visible = false;
    let hidden_request = edit(&hidden, request.action.clone());
    assert!(cad_edit::preview(&hidden, &hidden_request).is_err());
    let mut changed = initial.clone();
    changed.drawings.cad_underlays[0].frame = Some(frame.clone());
    assert!(cad_edit::preview(&changed, &request).is_err());
    let mut other_view = initial.clone();
    other_view.plan_options.active_worksheet = None;
    assert!(cad_edit::preview(&other_view, &request).is_err());
    let copy = edit(
        &changed,
        CadAction::Move {
            offset: Point::new(2., 3.),
            copy: true,
        },
    );
    let copied = cad_edit::preview(&changed, &copy).unwrap().unwrap();
    assert_eq!(copied.frame, Some(frame));
    assert_ne!(copied.id, changed.drawings.cad_underlays[0].id);
    let invalid = edit(
        &initial,
        CadAction::SetFrame {
            frame: Some(CadFrame::rectangle([0., 0., 0., 1.])),
        },
    );
    assert!(cad_edit::preview(&initial, &invalid).is_err());
    assert_eq!(initial.drawings.cad_underlays[0].frame, None);
}

#[test]
fn cad_display_order_uses_shared_history_and_copy_preserves_the_placement_level() {
    use openarchi_core::{
        drawings,
        model::{Material, Shape},
    };
    let fixture = Fixture::new();
    let mut project = fixture.project();
    let id = project.drawings.cad_underlays[0].id;
    let worksheet = project.plan_options.active_worksheet;
    project.plan_options.active_worksheet = None;
    let wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(5., 0.),
            thickness: 0.2,
            height: 3.,
        },
    );
    let zone = project.add(
        0,
        Material::Plaster,
        Shape::Zone {
            spec: openarchi_core::zones::ZoneSpec {
                outline: vec![
                    Point::new(0., 0.),
                    Point::new(4., 0.),
                    Point::new(4., 4.),
                    Point::new(0., 4.),
                ],
                holes: vec![],
                height: 3.,
                bottom_offset: 0.,
                surface: Default::default(),
                purpose: "test".into(),
                label_position: None,
            },
        },
    );
    project.plan_options.active_worksheet = worksheet;
    let mut editor = Editor::new(project);
    let initial = editor.project.clone();
    let document = drawings::reorder_external(&editor.project, id, 2).unwrap();
    assert!(
        drawings::external_level(&document, id)
            < openarchi_core::display_order::level(
                &editor.project,
                editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == wall)
                    .unwrap()
            )
    );
    let stamp = editor
        .project
        .elements
        .iter()
        .find(|e| e.id == zone)
        .unwrap();
    assert!(
        drawings::external_level(&document, id)
            < openarchi_core::display_order::zone_label_level(&editor.project, stamp)
    );
    editor
        .apply(ModelCommand::SetDrawings { document })
        .unwrap();
    let reordered = editor.project.clone();
    assert_eq!(initial.elements, reordered.elements);
    assert_eq!(initial.drawings.cad_sources, reordered.drawings.cad_sources);
    editor.undo();
    assert_eq!(editor.project, initial);
    editor.redo();
    assert_eq!(editor.project, reordered);
    let level = drawings::external_level(&editor.project.drawings, id);
    let copied = cad_edit::apply(
        &editor.project,
        &edit(
            &editor.project,
            CadAction::Move {
                offset: Point::new(1., 0.),
                copy: true,
            },
        ),
    )
    .unwrap();
    assert_eq!(
        drawings::external_level(&copied.document, copied.result_id.unwrap()),
        level
    );
    let reset = drawings::reorder_external(&editor.project, id, 0).unwrap();
    assert!(!reset.external_display_order.contains_key(&id));
    let mut locked = editor.project.clone();
    locked.drawings.cad_underlays[0].locked = true;
    assert!(drawings::reorder_external(&locked, id, -2).is_err());
    assert_eq!(editor.project, reordered);
}

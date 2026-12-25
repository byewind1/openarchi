use openarchi_core::{
    application_host::{ApplicationHost, HostCommand},
    automation_registry::{self, NativeBatch},
    cutaway::{CutSurfaceAttributes, CutawayDocument, CutawayEdit as E, CuttingPlane},
    editor::Editor,
    model::Project,
    surfaces::SurfaceId,
    view_settings::Model3dStyle,
};
use serde_json::json;

fn enabled() -> CutawayDocument {
    E::SetEnabled { enabled: true }
        .apply(&CutawayDocument::default())
        .unwrap()
}
fn add(document: &CutawayDocument) -> CutawayDocument {
    E::AddPlane {
        normal: [0., 0., 2.],
        offset_m: 6.,
    }
    .apply(document)
    .unwrap()
}
#[test]
fn plane_equation_normalizes_together_offsets_rotates_and_reverses_exact_halfspace() {
    let doc = add(&enabled());
    assert_eq!(
        doc.planes[0],
        CuttingPlane {
            id: 1,
            normal: [0., 0., 1.],
            offset_m: 3.
        }
    );
    let moved = E::OffsetPlane {
        id: 1,
        distance_m: 2.,
    }
    .apply(&doc)
    .unwrap();
    assert_eq!(moved.planes[0].offset_m, 5.);
    let x = E::SetPlane {
        id: 1,
        normal: [2., 0., 0.],
        offset_m: 4.,
    }
    .apply(&doc)
    .unwrap();
    let rotated = E::RotatePlane {
        id: 1,
        origin: [1., 0., 0.],
        axis: [0., 0., 3.],
        angle_degrees: 90.,
    }
    .apply(&x)
    .unwrap();
    let p = &rotated.planes[0];
    assert!(p.normal[0].abs() < 1e-12 && (p.normal[1] - 1.).abs() < 1e-12);
    assert!((p.offset_m - 1.).abs() < 1e-12); // x=2 about x=1 becomes y=1
    let reverse = E::ReversePlane { id: 1 }.apply(&rotated).unwrap();
    assert_eq!(reverse.planes[0].normal, p.normal.map(|v| -v));
    assert_eq!(reverse.planes[0].offset_m, -p.offset_m);
    assert_eq!(E::ReversePlane { id: 1 }.apply(&reverse).unwrap(), rotated);
}
#[test]
fn visibility_preserves_planes_and_custom_values_capacity_and_identity_are_protected() {
    let mut doc = enabled();
    for _ in 0..9 {
        doc = add(&doc);
    }
    let full = doc.clone();
    assert!(
        E::AddPlane {
            normal: [1., 0., 0.],
            offset_m: 2.
        }
        .apply(&doc)
        .is_err()
    );
    assert_eq!(doc, full);
    doc = E::SetShowPlanes { show_planes: false }.apply(&doc).unwrap();
    assert_eq!(doc.active_planes().len(), 9);
    let off = E::SetEnabled { enabled: false }.apply(&doc).unwrap();
    assert_eq!(off.active_planes(), &[]);
    assert_eq!(off.planes, doc.planes);
    assert!(
        E::AddPlane {
            normal: [1., 0., 0.],
            offset_m: 2.
        }
        .apply(&off)
        .is_err()
    );
    let attributes = CutSurfaceAttributes {
        use_element_attributes: false,
        surface: SurfaceId::Timber,
        pen: 17,
    };
    doc = E::SetAttributes {
        attributes: attributes.clone(),
    }
    .apply(&doc)
    .unwrap();
    let mut inherit = attributes.clone();
    inherit.use_element_attributes = true;
    doc = E::SetAttributes {
        attributes: inherit,
    }
    .apply(&doc)
    .unwrap();
    assert_eq!(doc.attributes.surface, SurfaceId::Timber);
    assert_eq!(doc.attributes.pen, 17);
    doc = E::DeletePlane { id: 4 }.apply(&doc).unwrap();
    doc = add(&doc);
    assert_eq!(doc.planes.last().unwrap().id, 10);
    doc = E::DeleteAll.apply(&doc).unwrap();
    assert_eq!(doc.next_id, 11);
    doc = add(&doc);
    assert_eq!(doc.planes[0].id, 11);
}
#[test]
fn invalid_inputs_reject_without_altering_document_and_project_references_are_checked() {
    let doc = add(&enabled());
    for edit in [
        E::SetPlane {
            id: 99,
            normal: [1., 0., 0.],
            offset_m: 0.,
        },
        E::SetPlane {
            id: 1,
            normal: [0.; 3],
            offset_m: 0.,
        },
        E::SetPlane {
            id: 1,
            normal: [f64::NAN, 0., 0.],
            offset_m: 0.,
        },
        E::OffsetPlane {
            id: 1,
            distance_m: f64::INFINITY,
        },
        E::RotatePlane {
            id: 1,
            origin: [0.; 3],
            axis: [0.; 3],
            angle_degrees: 20.,
        },
        E::RotatePlane {
            id: 1,
            origin: [0.; 3],
            axis: [0., 0., 1.],
            angle_degrees: f64::NAN,
        },
        E::SetAttributes {
            attributes: CutSurfaceAttributes {
                pen: 256,
                ..Default::default()
            },
        },
        E::DeletePlane { id: 99 },
    ] {
        assert!(edit.apply(&doc).is_err(), "{edit:?}");
    }
    let original = doc.clone();
    let mut project = Project::default();
    project.plan_options.cutaway = doc;
    assert_eq!(project.plan_options.cutaway, original);
    assert!(
        E::SetAttributes {
            attributes: CutSurfaceAttributes {
                surface: SurfaceId(u32::MAX),
                ..Default::default()
            }
        }
        .command(&project)
        .is_err()
    );
    project.plan_options.cutaway.attributes.surface = SurfaceId(u32::MAX);
    assert!(project.validate().is_err());
}
#[test]
fn ordered_cli_batch_composes_with_style_and_one_undo_persistence_and_host_path() {
    let mut editor = Editor::new(Project::default());
    let before = editor.project.clone();
    let input = json!({"version":1,"edits":[
        {"operation":"set3d_style","style":"wireframe"},
        {"operation":"cutaway","edit":{"action":"set_enabled","enabled":true}},
        {"operation":"cutaway","edit":{"action":"add_plane","normal":[0,0,2],"offset_m":6}},
        {"operation":"set3d_style","style":"shaded"},
        {"operation":"cutaway","edit":{"action":"offset_plane","id":1,"distance_m":1}},
        {"operation":"cutaway","edit":{"action":"set_show_planes","show_planes":false}}
    ]});
    let batch: NativeBatch = serde_json::from_value(input.clone()).unwrap();
    let discovered: openarchi_core::automation_registry::DiscoveredBatch =
        serde_json::from_value(input).unwrap();
    let lower = batch.lower(&editor).unwrap();
    assert_eq!(discovered.resolve().unwrap().lower(&editor).unwrap(), lower);
    let prepared = editor.prepare_batch_change(0, &lower).unwrap();
    assert_eq!(editor.project, before);
    let receipt = editor.commit_change("cutaway-composed", &prepared).unwrap();
    assert!(receipt.changed_ids.is_empty());
    assert_eq!(editor.undo.len(), 1);
    assert_eq!(
        editor.project.plan_options.model_3d_style,
        Model3dStyle::Shaded
    );
    let doc = &editor.project.plan_options.cutaway;
    assert!(doc.enabled && !doc.show_planes);
    assert_eq!(doc.planes[0].offset_m, 4.);
    let saved = serde_json::to_string(&editor.project).unwrap();
    assert_eq!(
        serde_json::from_str::<Project>(&saved).unwrap(),
        editor.project
    );
    editor.undo();
    assert_eq!(editor.project, before);
    editor.redo();
    assert_eq!(serde_json::to_string(&editor.project).unwrap(), saved);
    // zone_3d_display extends set3d_style without adding top-level schema commands.
    let zone_input = json!({"version":1,"edits":[
        {"operation":"set3d_style","zone_3d_display":"translucent"}
    ]});
    let zone_batch: NativeBatch = serde_json::from_value(zone_input.clone()).unwrap();
    let zone_disc: openarchi_core::automation_registry::DiscoveredBatch =
        serde_json::from_value(zone_input).unwrap();
    let zone_lower = zone_batch.lower(&editor).unwrap();
    assert_eq!(
        zone_disc.resolve().unwrap().lower(&editor).unwrap(),
        zone_lower
    );
    let zone_prep = editor
        .prepare_batch_change(editor.revision, &zone_lower)
        .unwrap();
    editor
        .commit_change("zone-translucent", &zone_prep)
        .unwrap();
    assert_eq!(
        editor.project.plan_options.zone_3d_display,
        openarchi_core::view_settings::Zone3dDisplayMode::Translucent
    );
    assert_eq!(
        editor.project.plan_options.model_3d_style,
        Model3dStyle::Shaded
    );
    // Empty set3d_style rejects with a Steering Error when preparing the batch.
    let empty_batch: NativeBatch =
        serde_json::from_value(json!({"version":1,"edits":[{"operation":"set3d_style"}]})).unwrap();
    let empty_lower = empty_batch.lower(&editor).unwrap();
    let err = match editor.prepare_batch_change(editor.revision, &empty_lower) {
        Ok(_) => panic!("empty set3d_style should be rejected"),
        Err(err) => err,
    };
    assert!(err.message.contains("zone_3d_display"), "{}", err.message);
    let mut host = ApplicationHost::new(before.clone());
    let command = E::SetEnabled { enabled: true }
        .command(&host.document.editor.project)
        .unwrap();
    host.dispatch(
        host.context(),
        HostCommand::Apply {
            request_id: "native-cutaway".into(),
            commands: vec![command],
        },
    )
    .unwrap();
    assert!(host.document.editor.project.plan_options.cutaway.enabled);
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, before);
}
#[test]
fn old_projects_omit_default_state_and_invalid_late_edit_keeps_entire_batch_atomic() {
    let editor = Editor::new(Project::default());
    let old = serde_json::to_value(&editor.project).unwrap();
    assert!(old["plan_options"].get("cutaway").is_none());
    assert_eq!(
        serde_json::from_value::<Project>(old)
            .unwrap()
            .plan_options
            .cutaway,
        CutawayDocument::default()
    );
    let before = editor.project.clone();
    let batch: NativeBatch = serde_json::from_value(json!({"version":1,"edits":[
        {"operation":"cutaway","edit":{"action":"set_enabled","enabled":true}},
        {"operation":"cutaway","edit":{"action":"add_plane","normal":[0,0,1],"offset_m":3}},
        {"operation":"cutaway","edit":{"action":"offset_plane","id":999,"distance_m":1}}
    ]}))
    .unwrap();
    assert!(
        editor
            .prepare_batch_change(0, &batch.lower(&editor).unwrap())
            .is_err()
    );
    assert_eq!(editor.project, before);
    assert!(editor.undo.is_empty());
    let descriptor = automation_registry::describe("cutaway").unwrap();
    assert_eq!(descriptor["units"]["length"], "m");
    assert!(descriptor["input_schema"]["$defs"]["CutawayEdit"].is_object());
    assert!(automation_registry::command_names().contains(&"cutaway"));
    let mut bad = descriptor["example"].clone();
    bad["edits"][0]["edit"]["unrecognized"] = json!(1);
    assert!(serde_json::from_value::<NativeBatch>(bad).is_err());
    // A no-op command does not create an undo record or change revision.
    let no_op = E::SetEnabled { enabled: false }
        .command(&editor.project)
        .unwrap();
    assert!(editor.prepare_change(0, vec![no_op]).is_err());
}

#[test]
fn cutaway_service_refuses_missing_permission_and_never_renews_authority_after_manual_edit() {
    use openarchi_core::{
        automation::ReadService,
        automation_change::{ChangeService, Commit, PrepareNative},
    };
    let mut editor = Editor::new(Project::default());
    let read = ReadService::new("cutaway-authority".into());
    let target = read.target(&editor);
    let request = PrepareNative {
        target: target.clone(),
        expected_revision: 0,
        expected_context_revision: None,
        change: serde_json::from_value(json!({"version":1,"edits":[
            {"operation":"cutaway","edit":{"action":"set_enabled","enabled":true}}
        ]}))
        .unwrap(),
    };
    let mut service = ChangeService::new("cutaway-authority".into(), false);
    assert_eq!(
        service.prepare_native(&editor, request.clone())["error"]["code"],
        "WRITE_NOT_AUTHORIZED"
    );
    assert!(editor.project.plan_options.cutaway.is_default());
    service.authorize_current(&editor);
    let preview = service.prepare_native(&editor, request.clone());
    let id = preview["result"]["preview_id"].as_str().unwrap().to_owned();
    // An intervening native setting edit invalidates the remote preview and grant.
    let command = E::SetShowPlanes { show_planes: false }
        .command(&editor.project)
        .unwrap();
    editor.apply(command).unwrap();
    let before = editor.project.clone();
    let mut fresh = request;
    fresh.expected_revision = editor.revision;
    let _ = read.context(&editor, &target).unwrap();
    assert_eq!(
        service.prepare_native(&editor, fresh)["error"]["code"],
        "WRITE_AUTHORIZATION_SUSPENDED"
    );
    assert!(
        service.commit(
            &mut editor,
            Commit {
                target,
                preview_id: id,
                request_id: "cutaway-stale-native".into()
            }
        )["error"]
            .is_object()
    );
    assert_eq!(editor.project, before);
}

#[test]
fn retained_custom_surface_blocks_delete_even_with_inherited_attributes_and_disabled_cutaway() {
    use openarchi_core::command::ModelCommand;
    let mut project = Project::default();
    let custom = project
        .surfaces
        .add("Retained cut surface".into(), [22, 44, 66], 0);
    project.plan_options.cutaway.attributes.surface = custom;
    assert!(
        project
            .plan_options
            .cutaway
            .attributes
            .use_element_attributes
    );
    assert!(!project.plan_options.cutaway.enabled);
    project.validate().unwrap();
    let editor = Editor::new(project.clone());
    let mut without = project.surfaces.clone();
    without.remove(custom).unwrap();
    assert!(
        editor
            .prepare_change(0, vec![ModelCommand::SetSurfaces { library: without }])
            .is_err()
    );
    assert_eq!(editor.project, project);
    assert!(editor.undo.is_empty());
}

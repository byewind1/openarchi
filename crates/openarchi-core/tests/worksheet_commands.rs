use openarchi_core::{
    automation::ReadService,
    automation_registry::{DiscoveredBatch, NativeBatch, describe},
    cad_reference::{Blob, Report, Source, Transform, Underlay},
    command::ModelCommand,
    drawings::{DrawingPlacement, SourcePage, Worksheet},
    editor::Editor,
    model::{Material, ModelAdapter, Point, Project, Shape},
    storage::JsonAdapter,
    trace::TraceReference,
    worksheet::{self, Edit},
};
use serde_json::{Value, json};

fn batch(edits: Vec<Value>) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"edits":edits.into_iter().map(|edit|json!({"operation":"worksheet","edit":edit})).collect::<Vec<_>>()})).unwrap()
}
fn commit(editor: &mut Editor, request: &NativeBatch, id: &str) {
    let before = editor.project.clone();
    let undo = editor.undo.len();
    let raw = request.lower(editor).unwrap();
    let prepared = editor.prepare_batch_change(editor.revision, &raw).unwrap();
    assert_eq!(editor.project, before);
    assert_eq!(editor.undo.len(), undo);
    editor.commit_change(id, &prepared).unwrap();
}
fn project() -> Project {
    let mut p = Project::default();
    p.drawings.worksheets.push(Worksheet {
        id: 1,
        name: "独立工作表".into(),
    });
    p
}
fn remove() -> Edit {
    Edit::Remove {
        id: 1,
        expected_name: "独立工作表".into(),
    }
}
fn placement() -> DrawingPlacement {
    DrawingPlacement {
        worksheet: Some(1),
        story: 0,
        origin: Point::default(),
        angle: 0.,
        visible: true,
        opacity: 255,
        frame: None,
    }
}
fn page(id: u64, placement: Option<DrawingPlacement>) -> SourcePage {
    SourcePage {
        id,
        name: "synthetic".into(),
        sha256: "0".repeat(64),
        path: "synthetic.png".into(),
        pixels: [10, 10],
        display_scale: [1., 1.],
        placement,
        linked_source: None,
    }
}

#[test]
fn worksheet_transactions_cancel_compose_undo_and_roundtrip() {
    let mut editor = Editor::new(Project::default());
    let before = editor.project.clone();
    let create = batch(vec![json!({"action":"create","name":"  方案研究  "})]);
    let raw = create.lower(&editor).unwrap();
    let cancelled = editor.prepare_batch_change(editor.revision, &raw).unwrap();
    drop(cancelled);
    assert_eq!(editor.project, before);
    assert!(editor.undo.is_empty());
    commit(&mut editor, &create, "worksheet-create");
    assert_eq!(editor.project.drawings.worksheets[0].id, 1);
    assert_eq!(editor.project.drawings.worksheets[0].name, "  方案研究  ");
    assert_eq!(editor.project.plan_options.active_worksheet, None);
    let created = editor.project.clone();
    commit(
        &mut editor,
        &batch(vec![
            json!({"action":"rename","id":1,"expected_name":"  方案研究  ","name":"场地研究"}),
            json!({"action":"create","name":"待删除"}),
            json!({"action":"remove","id":2,"expected_name":"待删除"}),
        ]),
        "worksheet-compose",
    );
    assert_eq!(editor.undo.len(), 2);
    assert_eq!(editor.project.drawings.worksheets.len(), 1);
    assert_eq!(editor.project.drawings.worksheets[0].name, "场地研究");
    let accepted = editor.project.clone();
    assert_eq!(
        JsonAdapter
            .import(&JsonAdapter.export(&accepted).unwrap())
            .unwrap(),
        accepted
    );
    editor.undo();
    assert_eq!(editor.project, created);
    editor.redo();
    assert_eq!(editor.project, accepted);
    commit(
        &mut editor,
        &batch(vec![
            json!({"action":"remove","id":1,"expected_name":"场地研究"}),
        ]),
        "worksheet-remove",
    );
    assert!(editor.project.drawings.worksheets.is_empty());
    editor.undo();
    assert_eq!(editor.project, accepted);
}

#[test]
fn invalid_names_stale_names_legacy_page_ids_and_mixed_batches_refuse_atomically() {
    let mut p = project();
    p.drawings.pages.push(page(8, None));
    let editor = Editor::new(p.clone());
    for name in [
        "".to_string(),
        "   ".into(),
        "bad\nname".into(),
        "a".repeat(257),
    ] {
        assert!(
            worksheet::plan(&p, &Edit::Create { name })
                .unwrap_err()
                .contains("WORKSHEET_INVALID_NAME")
        );
    }
    for edit in [
        Edit::Rename {
            id: 1,
            expected_name: "stale".into(),
            name: "new".into(),
        },
        Edit::Remove {
            id: 1,
            expected_name: "stale".into(),
        },
    ] {
        assert!(
            worksheet::plan(&p, &edit)
                .unwrap_err()
                .contains("WORKSHEET_NAME_CONFLICT")
        );
    }
    assert!(
        worksheet::plan(
            &p,
            &Edit::Remove {
                id: 8,
                expected_name: "synthetic".into()
            }
        )
        .unwrap_err()
        .contains("WORKSHEET_NOT_FOUND")
    );
    let (draft, id) = worksheet::plan(&p, &Edit::Create { name: "new".into() }).unwrap();
    assert_eq!(id, Some(9));
    assert_eq!(draft.pages, p.drawings.pages);
    assert!(
        serde_json::from_value::<Edit>(json!({"action":"create","name":"x","unknown":true}))
            .is_err()
    );
    let request: NativeBatch = serde_json::from_value(json!({"version":1,"creates":[{"name":"line","story":0,"layer":1,"material":"plaster","geometry":{"type":"line","start":{"x":0.,"y":0.},"end":{"x":1.,"y":0.}}}],"edits":[{"operation":"worksheet","edit":{"action":"create","name":"x"}}]})).unwrap();
    let raw = request.lower(&editor).unwrap();
    assert_eq!(
        editor
            .prepare_batch_change(editor.revision, &raw)
            .err()
            .unwrap()
            .code,
        "WORKSHEET_REQUIRES_SEPARATE_BATCH"
    );
    assert_eq!(editor.project, p);
    assert!(editor.undo.is_empty());
}

#[test]
fn worksheet_removal_protects_elements_images_cad_active_view_and_trace() {
    let mut cases = vec![];
    let mut p = project();
    p.add(
        0,
        Material::Plaster,
        Shape::Polyline {
            points: vec![Point::new(0., 0.), Point::new(1., 0.)],
            arcs: vec![],
        },
    );
    p.elements[0].worksheet = Some(1);
    cases.push(p);
    let mut p = project();
    p.drawings.pages.push(page(2, Some(placement())));
    cases.push(p);
    let mut p = project();
    let blob = Blob {
        path: "synthetic.dxf".into(),
        sha256: "0".repeat(64),
    };
    p.drawings.cad_sources.push(Source {
        id: 2,
        name: "synthetic".into(),
        original: blob.clone(),
        dxf: blob.clone(),
        parsed: blob,
        linked_path: "synthetic.dxf".into(),
        report: Report::default(),
        layer_mapping: Default::default(),
        data: None,
        load_error: None,
    });
    p.drawings.cad_underlays.push(Underlay {
        id: 3,
        worksheet: 1,
        source: 2,
        transform: Transform::default(),
        frame: None,
        visible: true,
        show_3d: false,
        show_plan: false,
        locked: true,
        fade: 0,
        xray: false,
        hidden_layers: Default::default(),
        partial_accepted: true,
    });
    cases.push(p);
    let mut p = project();
    p.trace.recent.push(TraceReference::Worksheet(1));
    cases.push(p);
    let mut p = project();
    p.drawings
        .reference_sources
        .push(openarchi_core::external::ReferenceSource {
            id: 2,
            name: "synthetic reference".into(),
            path: "synthetic.json".into(),
            sha256: "0".repeat(64),
            kind: openarchi_core::external::ReferenceKind::Hotlink,
            elements: vec![],
            stories: p.stories.clone(),
            layers: p.layers.clone(),
        });
    p.drawings
        .reference_instances
        .push(openarchi_core::external::ReferenceInstance {
            id: 3,
            source: 2,
            placement: placement(),
            elements: vec![],
            loaded: true,
        });
    cases.push(p);
    let mut p = project();
    p.drawings.publication.next_id = 2;
    p.drawings
        .publication
        .views
        .push(openarchi_core::publication::SavedView {
            id: 1,
            name: "saved worksheet".into(),
            story: 0,
            worksheet: Some(1),
            crop_m: [0., 0., 10., 10.],
            scale: p.plan_options.drawing_scale,
            plan_options: p.plan_options.clone(),
            layer_states: vec![],
        });
    cases.push(p);
    for p in cases {
        p.validate().unwrap();
        assert!(
            worksheet::plan(&p, &remove())
                .unwrap_err()
                .contains("WORKSHEET_REFERENCED")
        );
        let editor = Editor::new(p.clone());
        let raw = batch(vec![serde_json::to_value(remove()).unwrap()])
            .lower(&editor)
            .unwrap();
        assert!(editor.prepare_batch_change(editor.revision, &raw).is_err());
        assert_eq!(editor.project, p);
        assert!(editor.undo.is_empty());
    }
    let mut p = project();
    p.plan_options.active_worksheet = Some(1);
    assert!(
        worksheet::plan(&p, &remove())
            .unwrap_err()
            .contains("WORKSHEET_ACTIVE")
    );
}

#[test]
fn discovery_context_and_revision_guard_share_the_worksheet_contract() {
    let contract = describe("worksheet").unwrap();
    assert_eq!(
        contract["parameters_schema"]["properties"]["operation"]["const"],
        "worksheet"
    );
    assert!(contract["parameters_schema"]["$defs"]["WorksheetEdit"].is_object());
    let discovered: DiscoveredBatch = serde_json::from_value(json!({"version":1,"edits":[{"operation":"worksheet","edit":{"action":"create","name":"Agent worksheet"}}]})).unwrap();
    let mut editor = Editor::new(project());
    let native = discovered.resolve().unwrap();
    let prepared = editor
        .prepare_batch_change(editor.revision, &native.lower(&editor).unwrap())
        .unwrap();
    let (document, _) = worksheet::plan(
        &editor.project,
        &Edit::Rename {
            id: 1,
            expected_name: "独立工作表".into(),
            name: "人工修改".into(),
        },
    )
    .unwrap();
    editor
        .apply(ModelCommand::SetDrawings { document })
        .unwrap();
    let manual = editor.project.clone();
    assert!(editor.commit_change("worksheet-stale", &prepared).is_err());
    assert_eq!(editor.project, manual);
    let service = ReadService::new("worksheet-test".into());
    let target = service.target(&editor);
    let before = service.context_revision(&editor);
    let result = service.context(&editor, &target).unwrap();
    assert_eq!(result["worksheets"], json!([{"id":1,"name":"人工修改"}]));
    assert!(result["active_worksheet"].is_null());
    editor.project.plan_options.active_worksheet = Some(1);
    assert_ne!(service.context_revision(&editor), before);
    assert_eq!(
        service.context(&editor, &target).unwrap()["active_worksheet"],
        1
    );
}

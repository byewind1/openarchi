use glam::DVec3;
use openarchi_core::{
    automation_registry::NativeBatch,
    derivation_cache::{GeometrySource, NominalMeasure},
    editor::Editor,
    model::{ModelAdapter, Point, Project, Shape},
    railing::{self, RailingSpec},
    storage::JsonAdapter,
};
use serde_json::{Value, json};

fn batch(spec: RailingSpec) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"creates":[{"name":"guard","story":0,"layer":1,"material":"plaster","geometry":{"type":"railing","spec":spec}}]})).unwrap()
}
fn commit(editor: &mut Editor, batch: &NativeBatch, request: &str) {
    let before = editor.project.clone();
    let change = batch.lower(editor).unwrap();
    let prepared = editor
        .prepare_batch_change(editor.revision, &change)
        .unwrap();
    assert_eq!(editor.project, before);
    editor.commit_change(request, &prepared).unwrap();
}

#[test]
fn railing_is_one_typed_element_with_full_parameter_update_and_native_roundtrip() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let spec = RailingSpec::default();
    commit(&mut editor, &batch(spec.clone()), "railing-create");
    assert_eq!(editor.project.elements.len(), 1);
    let element = &editor.project.elements[0];
    let id = element.id;
    assert_eq!(element.kind(), "Railing");
    assert!(matches!(&element.shape, Shape::Railing { spec: actual } if actual == &spec));
    assert_eq!(editor.undo.len(), 1);
    let mut altered = spec.clone();
    altered.height = 1.4;
    altered.rail_top_heights = vec![0.45, 0.9];
    let update: NativeBatch = serde_json::from_value(json!({"version":1,"edits":[{"operation":"update","target":{"kind":"existing","value":id},"geometry":{"type":"railing","spec":altered}}]})).unwrap();
    commit(&mut editor, &update, "railing-update");
    assert_eq!(editor.project.elements[0].id, id);
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::Railing {spec:actual} if actual == &altered)
    );
    let saved = JsonAdapter.export(&editor.project).unwrap();
    let value: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(value["schema_version"], 48);
    assert_eq!(JsonAdapter.import(&saved).unwrap(), editor.project);
    let mut downgraded = value;
    downgraded["schema_version"] = json!(47);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&downgraded).unwrap())
            .is_err()
    );
    editor.undo();
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::Railing {spec:actual} if actual == &spec)
    );
    editor.redo();
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::Railing {spec:actual} if actual == &altered)
    );
    editor.undo();
    editor.undo();
    assert_eq!(editor.project, baseline);
    assert_ne!(
        serde_json::from_slice::<Value>(&JsonAdapter.export(&baseline).unwrap()).unwrap()["schema_version"],
        48
    );
}

#[test]
fn railing_queries_use_components_and_never_claim_net_material_volume() {
    let mut editor = Editor::new(Project::default());
    commit(
        &mut editor,
        &batch(RailingSpec {
            post_width: 0.2,
            rail_width: 0.02,
            ..Default::default()
        }),
        "railing-query",
    );
    let element = &editor.project.elements[0];
    let source = GeometrySource::Railing(railing::derive(&editor.project, element).unwrap());
    assert_eq!(source.nominal_measure(), NominalMeasure::LengthM(3.));
    assert_eq!(source.material_volume_m3(), None);
    assert_eq!(
        source
            .ray_hit(DVec3::new(0.5, -1., 0.5), DVec3::Y, None, None)
            .unwrap(),
        None
    );
    assert!(
        source
            .ray_hit(DVec3::new(1., -1., 0.5), DVec3::Y, None, None)
            .unwrap()
            .is_some()
    );
    let gap = [
        Point::new(0.4, 0.04),
        Point::new(0.6, 0.04),
        Point::new(0.6, 0.08),
        Point::new(0.4, 0.08),
    ];
    assert!(!source.intersects_polygon(&gap).unwrap());
    assert!(!source.fully_inside_polygon(&gap).unwrap());
    let whole = [
        Point::new(-1., -1.),
        Point::new(4., -1.),
        Point::new(4., 1.),
        Point::new(-1., 1.),
    ];
    assert!(source.fully_inside_polygon(&whole).unwrap());
}

#[test]
fn railing_selection_rotation_uses_member_bounds_and_is_undoable() {
    let mut editor = Editor::new(Project::default());
    let spec = RailingSpec::default();
    commit(&mut editor, &batch(spec.clone()), "rotate-railing-create");
    editor.set_selection(vec![editor.project.elements[0].id]);
    editor.rotate_selection_quarter_turn(false);
    let Shape::Railing { spec: rotated } = &editor.project.elements[0].shape else {
        panic!("Railing identity changed");
    };
    assert!(
        rotated.start.distance(Point::new(1.5, -1.5)) < 1e-8,
        "{rotated:?}; {}",
        editor.status
    );
    assert!(rotated.end.distance(Point::new(1.5, 1.5)) < 1e-8);
    assert_eq!(rotated.height, spec.height);
    editor.undo();
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::Railing {spec: actual} if actual == &spec)
    );
    editor.redo();
    assert_ne!(editor.project.elements[0].shape, Shape::Railing { spec });
}

#[test]
fn railing_refuses_invalid_parameters_type_replacement_and_worksheet_scope() {
    let mut editor = Editor::new(Project::default());
    let mut invalid = RailingSpec::default();
    invalid.post_spacing = 0.;
    assert!(batch(invalid).lower(&editor).is_err());
    commit(
        &mut editor,
        &batch(RailingSpec::default()),
        "railing-original",
    );
    let id = editor.project.elements[0].id;
    let update: NativeBatch = serde_json::from_value(json!({"version":1,"edits":[{"operation":"update","target":{"kind":"existing","value":id},"geometry":{"type":"line","start":{"x":0.,"y":0.},"end":{"x":1.,"y":0.}}}]})).unwrap();
    assert!(update.lower(&editor).is_err());
    editor
        .project
        .drawings
        .worksheets
        .push(openarchi_core::drawings::Worksheet {
            id: 1,
            name: "二维".into(),
        });
    editor.switch_worksheet(Some(1));
    let change = batch(RailingSpec::default()).lower(&editor);
    assert!(
        change.is_err()
            || editor
                .prepare_batch_change(editor.revision, &change.unwrap())
                .is_err()
    );
}

#[test]
fn railing_format_48_preserves_publication_47_and_rejects_false_version_claims() {
    let mut content = Editor::new(Project::default());
    let line: NativeBatch = serde_json::from_value(json!({"version":1,"creates":[{"name":"view-content","story":0,"layer":0,"material":"plaster","geometry":{"type":"line","start":{"x":0.,"y":0.},"end":{"x":3.,"y":0.}}}]})).unwrap();
    commit(&mut content, &line, "publication-content");
    let mut project = content.project;
    project.drawings = openarchi_core::publication::apply(
        &project,
        &openarchi_core::publication::Edit::CreateView {
            name: "栏杆平面视图".into(),
            story: 0,
            worksheet: None,
            crop_m: [-1., -1., 5., 3.],
            scale: 100,
        },
    )
    .unwrap();
    let publication_only = JsonAdapter.export(&project).unwrap();
    let mut value: Value = serde_json::from_slice(&publication_only).unwrap();
    assert_eq!(value["schema_version"], 47);
    assert_eq!(JsonAdapter.import(&publication_only).unwrap(), project);
    value["schema_version"] = json!(48);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&value).unwrap())
            .is_err()
    );
    let publication = project.drawings.publication.clone();
    let mut editor = Editor::new(project);
    commit(
        &mut editor,
        &batch(RailingSpec::default()),
        "railing-with-publication",
    );
    let exported = JsonAdapter.export(&editor.project).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&exported).unwrap()["schema_version"],
        48
    );
    let reopened = JsonAdapter.import(&exported).unwrap();
    assert_eq!(reopened, editor.project);
    assert_eq!(reopened.drawings.publication, publication);
}

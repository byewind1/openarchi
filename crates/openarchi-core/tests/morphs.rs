use glam::DVec3;
use openarchi_core::{
    automation::{Query, ReadService},
    automation_registry::{DiscoveredBatch, Geometry, NativeBatch, describe},
    derivation_cache::{GeometrySource, NominalMeasure},
    editor::Editor,
    model::{ModelAdapter, Point, Project, Shape},
    morph::{self, MorphSpec},
    storage::{self, JsonAdapter},
};
use serde_json::{Value, json};

fn create(geometry: Value) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"creates":[{
        "name":"authored","story":0,"layer":0,"material":"concrete","geometry":geometry
    }]}))
    .unwrap()
}
fn create_morph(spec: &MorphSpec) -> NativeBatch {
    create(json!({"type":"morph","spec":spec}))
}
fn update(id: u64, geometry: Value) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"edits":[{
        "operation":"update","target":{"kind":"existing","value":id},"geometry":geometry
    }]}))
    .unwrap()
}
fn commit(editor: &mut Editor, batch: &NativeBatch, request: &str) {
    let before = editor.project.clone();
    let history = editor.undo.len();
    let change = batch.lower(editor).unwrap();
    let prepared = editor
        .prepare_batch_change(editor.revision, &change)
        .unwrap();
    assert_eq!(editor.project, before);
    assert_eq!(editor.undo.len(), history);
    editor.commit_change(request, &prepared).unwrap();
}
fn roundtrip(project: &Project, version: u32) -> Value {
    let saved = JsonAdapter.export(project).unwrap();
    let wire: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(wire["schema_version"], version);
    assert_eq!(JsonAdapter.import(&saved).unwrap(), *project);
    wire
}
fn prism(outline: &[[f64; 2]], caps: &[[u32; 3]]) -> MorphSpec {
    let n = outline.len() as u32;
    let vertices = [0., 1.]
        .into_iter()
        .flat_map(|z| outline.iter().map(move |p| [p[0], p[1], z]))
        .collect();
    let mut faces = Vec::new();
    for &[a, b, c] in caps {
        faces.extend([[a, c, b], [a + n, b + n, c + n]]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        faces.extend([[i, j, j + n], [i, j + n, i + n]]);
    }
    MorphSpec { vertices, faces }
}

#[test]
fn morph_full_spec_update_keeps_identity_and_history_without_prepare_side_effects() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let authored = MorphSpec::default();
    let lowered = create_morph(&authored).lower(&editor).unwrap();
    let cancelled = editor
        .prepare_batch_change(editor.revision, &lowered)
        .unwrap();
    drop(cancelled);
    assert_eq!(editor.project, baseline);
    assert!(editor.undo.is_empty());
    commit(&mut editor, &create_morph(&authored), "morph-create");
    assert_eq!(editor.project.elements.len(), 1);
    let original = editor.project.elements[0].clone();
    let id = original.id;
    assert_eq!(original.kind(), "Morph");
    assert!(matches!(&original.shape, Shape::Morph { spec } if spec == &authored));
    let mut changed = authored.clone();
    changed.vertices[1][0] = 4.;
    commit(
        &mut editor,
        &update(id, json!({"type":"morph","spec":changed})),
        "morph-update",
    );
    let mut expected = original.clone();
    expected.shape = Shape::Morph {
        spec: changed.clone(),
    };
    assert_eq!(editor.project.elements[0], expected);
    assert_eq!(editor.undo.len(), 2);
    roundtrip(&editor.project, 52);
    editor.undo();
    assert_eq!(editor.project.elements[0], original);
    editor.redo();
    assert_eq!(editor.project.elements[0], expected);
    editor.undo();
    editor.undo();
    assert_eq!(editor.project, baseline);
    assert_ne!(
        serde_json::from_slice::<Value>(&JsonAdapter.export(&baseline).unwrap()).unwrap()["schema_version"],
        52
    );
}

#[test]
fn morph_concave_projection_material_volume_and_authored_query_are_independent() {
    let spec = prism(
        &[[0., 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]],
        &[[0, 1, 3], [1, 2, 3], [0, 3, 5], [3, 4, 5]],
    );
    let mut editor = Editor::new(Project::default());
    commit(&mut editor, &create_morph(&spec), "concave-morph");
    let element = &editor.project.elements[0];
    let source = GeometrySource::Morph(morph::derive(&editor.project, element).unwrap());
    assert_eq!(source.nominal_measure(), NominalMeasure::AreaM2(14.));
    assert_eq!(source.material_volume_m3(), Some(3.));
    assert_eq!(source.concept_volume_m3(), None);
    let gap = [
        Point::new(1.4, 1.4),
        Point::new(1.6, 1.4),
        Point::new(1.6, 1.6),
        Point::new(1.4, 1.6),
    ];
    assert!(!source.intersects_polygon(&gap).unwrap());
    assert!(!source.fully_inside_polygon(&gap).unwrap());
    assert_eq!(
        source
            .ray_hit(DVec3::new(1.5, 1.5, 3.), -DVec3::Z, None, None)
            .unwrap(),
        None
    );
    assert_eq!(
        source
            .ray_hit(DVec3::new(0.5, 1.5, 3.), -DVec3::Z * 7., None, None)
            .unwrap(),
        Some(2.)
    );
    let before = editor.project.clone();
    let service = ReadService::new("morph-independent-read".into());
    let result = service
        .query(
            &editor,
            &Query {
                design_scope: Default::default(),
                target: service.target(&editor),
                expected_revision: editor.revision,
                ids: vec![element.id],
                kind: Some("Morph".into()),
                story: Some(0),
                region: None,
                fields: vec![
                    "id".into(),
                    "shape".into(),
                    "bounds".into(),
                    "quantities".into(),
                ],
                limit: 1,
                cursor: None,
            },
        )
        .unwrap();
    assert_eq!(
        result["elements"][0]["shape"]["spec"],
        serde_json::to_value(&spec).unwrap()
    );
    assert_eq!(editor.project, before);
}

#[test]
fn morph_invalid_meshes_and_cross_type_or_worksheet_edits_refuse_atomically() {
    let mut editor = Editor::new(Project::default());
    let before = editor.project.clone();
    let mut bad = MorphSpec::default();
    bad.faces[0][0] = 500;
    assert!(create_morph(&bad).lower(&editor).is_err());
    let cube = prism(
        &[[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
        &[[0, 1, 2], [0, 2, 3]],
    );
    let mut crossed = cube.clone();
    crossed.vertices[4] = [0.4, 0.4, -0.5];
    let mut duplicate = cube.clone();
    duplicate.faces[0] = duplicate.faces[1];
    let mut open = cube.clone();
    open.faces.pop();
    let mut inverted = cube;
    for f in &mut inverted.faces {
        f.swap(1, 2);
    }
    for invalid in [crossed, duplicate, open, inverted] {
        let lower = create_morph(&invalid).lower(&editor).unwrap();
        assert!(
            editor
                .prepare_batch_change(editor.revision, &lower)
                .is_err()
        );
        assert_eq!(editor.project, before);
        assert!(editor.undo.is_empty());
    }
    commit(&mut editor, &create_morph(&MorphSpec::default()), "morph");
    let id = editor.project.elements[0].id;
    let line = json!({"type":"line","start":{"x":0.,"y":0.},"end":{"x":3.,"y":0.}});
    let railing = json!({"type":"railing","spec":openarchi_core::railing::RailingSpec::default()});
    for other in [line.clone(), railing] {
        assert!(update(id, other).lower(&editor).is_err());
    }
    commit(&mut editor, &create(line), "line");
    assert!(
        update(
            editor.project.elements[1].id,
            json!({"type":"morph","spec":MorphSpec::default()})
        )
        .lower(&editor)
        .is_err()
    );
    editor
        .project
        .drawings
        .worksheets
        .push(openarchi_core::drawings::Worksheet {
            id: 1,
            name: "二维工作表".into(),
        });
    editor.switch_worksheet(Some(1));
    assert!(create_morph(&MorphSpec::default()).lower(&editor).is_err());
}

#[test]
fn morph_discovery_has_exact_typed_parameters_and_discovered_lowering() {
    assert!(openarchi_core::automation_registry::COMMANDS.contains(&"morph"));
    let contract = describe("morph").unwrap();
    assert_eq!(contract["native_type"], true);
    assert_eq!(contract["limits"]["vertices"], json!([4, 512]));
    assert_eq!(contract["limits"]["faces"], json!([4, 1024]));
    assert!(
        contract["semantics"]
            .as_str()
            .unwrap()
            .contains("through-holes")
    );
    let parameters = contract["parameters_schema"].to_string();
    for field in [
        "vertices",
        "faces",
        "minItems",
        "maxItems",
        "additionalProperties",
    ] {
        assert!(parameters.contains(field), "{field}");
    }
    let discovered: DiscoveredBatch = serde_json::from_value(json!({"version":1,"creates":[{
        "name":"mesh","story":0,"layer":0,"material":"concrete",
        "geometry":{"command":"morph","parameters":{"spec":MorphSpec::default()}}
    }]}))
    .unwrap();
    let mut editor = Editor::new(Project::default());
    commit(
        &mut editor,
        &discovered.resolve().unwrap(),
        "discovered-morph",
    );
    assert_eq!(editor.project.elements[0].kind(), "Morph");
    let mut unknown = json!({"type":"morph","spec":MorphSpec::default()});
    unknown["spec"]["repair"] = json!(true);
    assert!(serde_json::from_value::<Geometry>(unknown).is_err());
}

#[test]
fn format52_preserves_real_publication_and_51_to_47_mixed_chain_on_disk() {
    let mut editor = Editor::new(Project::default());
    commit(
        &mut editor,
        &create(json!({"type":"line","start":{"x":0.,"y":0.},"end":{"x":8.,"y":0.}})),
        "publication-content",
    );
    let mut project = editor.project;
    project.drawings = openarchi_core::publication::apply(
        &project,
        &openarchi_core::publication::Edit::CreateView {
            name: "混合构件图".into(),
            story: 0,
            worksheet: None,
            crop_m: [-2., -2., 25., 8.],
            scale: 100,
        },
    )
    .unwrap();
    assert!(!project.drawings.publication.is_empty());
    roundtrip(&project, 47);
    let mut editor = Editor::new(project);
    for (command, spec, version) in [
        (
            "railing",
            serde_json::to_value(openarchi_core::railing::RailingSpec::default()).unwrap(),
            48,
        ),
        (
            "dimension",
            serde_json::to_value(openarchi_core::annotation::AnnotationSpec::default()).unwrap(),
            49,
        ),
        (
            "spline",
            serde_json::to_value(openarchi_core::spline::SplineSpec::default()).unwrap(),
            50,
        ),
        (
            "grid_element",
            serde_json::to_value(openarchi_core::grid_element::GridElementSpec::default()).unwrap(),
            51,
        ),
        (
            "morph",
            serde_json::to_value(MorphSpec::default()).unwrap(),
            52,
        ),
    ] {
        commit(
            &mut editor,
            &create(json!({"type":command,"spec":spec})),
            command,
        );
        roundtrip(&editor.project, version);
    }
    let wire = roundtrip(&editor.project, 52);
    for version in [47, 48, 49, 50, 51] {
        let mut false_version = wire.clone();
        false_version["schema_version"] = json!(version);
        assert!(
            JsonAdapter
                .import(&serde_json::to_vec(&false_version).unwrap())
                .is_err()
        );
    }
    let dir = std::env::temp_dir().join(format!(
        "openarchi-morph-roundtrip-{}",
        storage::new_document_identity()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("mixed.openarchi.json");
    storage::save(&editor.project, &path).unwrap();
    assert_eq!(storage::load(&path).unwrap(), editor.project);
    std::fs::remove_dir_all(&dir).unwrap();
    // Removing only Morph returns the genuine mixed document to version 51.
    editor
        .project
        .elements
        .retain(|e| !matches!(e.shape, Shape::Morph { .. }));
    let mut no_morph = roundtrip(&editor.project, 51);
    no_morph["schema_version"] = json!(52);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&no_morph).unwrap())
            .is_err()
    );
}

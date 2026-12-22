use openarchi_core::{
    annotation::{AnnotationMeasurement, AnnotationSpec},
    automation_registry::{DiscoveredBatch, Geometry, NativeBatch, describe},
    drafting::DraftingGeometry,
    editor::Editor,
    model::{ModelAdapter, Project, Shape},
    storage::JsonAdapter,
};
use serde_json::{Value, json};

fn geometries() -> Vec<Value> {
    [
        ("dimension",json!({"kind":"linear","start":{"x":0.,"y":0.},"end":{"x":3.,"y":4.},"axis_degrees":0.,"offset_m":-1.})),
        ("level_dimension",json!({"kind":"level","position":{"x":5.,"y":0.},"elevation_m":-1.2,"datum_m":0.3})),
        ("radial_dimension",json!({"kind":"radial","center":{"x":10.,"y":0.},"radius_m":2.5,"angle_degrees":30.})),
        ("angle_dimension",json!({"kind":"angular","center":{"x":15.,"y":0.},"start_angle_degrees":350.,"end_angle_degrees":10.,"clockwise":true,"arc_radius_m":2.})),
        ("label",json!({"kind":"label","position":{"x":20.,"y":1.},"anchor":{"x":19.,"y":0.},"text":"静态说明"})),
    ].into_iter().map(|(name, geometry)| json!({"type":name,"spec":{"mode":"static","geometry":geometry,"text_height_m":0.25,"marker_size_m":0.08,"length_decimals":3,"angle_decimals":2},"style":{"line_rgb":[20,80,140],"line_width_mm":0.18}})).collect()
}
fn create(geometries: Vec<Value>) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"creates":geometries.into_iter().enumerate().map(|(i,g)|json!({"name":format!("annotation_{i}"),"story":0,"layer":1,"material":"plaster","geometry":g})).collect::<Vec<_>>()})).unwrap()
}
fn commit(editor: &mut Editor, batch: &NativeBatch, request: &str) {
    let before = editor.project.clone();
    let undo = editor.undo.len();
    let prepared = editor
        .prepare_batch_change(editor.revision, &batch.lower(editor).unwrap())
        .unwrap();
    assert_eq!(editor.project, before);
    assert_eq!(editor.undo.len(), undo);
    editor.commit_change(request, &prepared).unwrap();
}
fn annotation(shape: &Shape) -> &AnnotationSpec {
    let Shape::Drafting { spec } = shape else {
        panic!("not native drafting")
    };
    let DraftingGeometry::Annotation { spec } = &spec.geometry else {
        panic!("not native annotation")
    };
    spec
}
fn update(id: u64, geometry: Value) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"edits":[{"operation":"update","target":{"kind":"existing","value":id},"geometry":geometry}]})).unwrap()
}

#[test]
fn five_static_annotations_create_update_undo_and_roundtrip_as_parameters() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    commit(&mut editor, &create(geometries()), "annotation-create");
    assert_eq!(editor.project.elements.len(), 5);
    assert_eq!(editor.undo.len(), 1);
    let expected = [
        Some(AnnotationMeasurement::Metres(3.)),
        Some(AnnotationMeasurement::Metres(-1.5)),
        Some(AnnotationMeasurement::Metres(2.5)),
        Some(AnnotationMeasurement::Degrees(340.)),
        None,
    ];
    let text = ["3.000 m", "-1.500 m", "R 2.500 m", "340.00°", "静态说明"];
    for ((element, measurement), text) in editor.project.elements.iter().zip(expected).zip(text) {
        let snapshot = annotation(&element.shape).derive().unwrap();
        assert_eq!(snapshot.measurement, measurement);
        assert_eq!(snapshot.text_runs[0].text, text);
    }
    let original = editor.project.clone();
    let id = editor.project.elements[0].id;
    let mut replacement = geometries()[0].clone();
    replacement["spec"]["geometry"]["axis_degrees"] = json!(90.);
    replacement.as_object_mut().unwrap().remove("style");
    commit(&mut editor, &update(id, replacement), "annotation-update");
    let element = &editor.project.elements[0];
    assert_eq!(element.id, id);
    assert_eq!(
        annotation(&element.shape).derive().unwrap().text_runs[0].text,
        "4.000 m"
    );
    let Shape::Drafting { spec } = &element.shape else {
        panic!()
    };
    assert_eq!(spec.style.line_rgb, [20, 80, 140]);
    assert_eq!(spec.style.line_width_mm, 0.18);
    let bytes = JsonAdapter.export(&editor.project).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["schema_version"], 49);
    assert!(
        wire["elements"][0]["shape"]["spec"]
            .get("plan_paths")
            .is_none()
    );
    assert!(
        wire["elements"][0]["shape"]["spec"]
            .get("text_runs")
            .is_none()
    );
    assert_eq!(JsonAdapter.import(&bytes).unwrap(), editor.project);
    editor.undo();
    assert_eq!(editor.project, original);
    editor.redo();
    assert_eq!(
        annotation(&editor.project.elements[0].shape)
            .derive()
            .unwrap()
            .text_runs[0]
            .text,
        "4.000 m"
    );
    editor.undo();
    editor.undo();
    assert_eq!(editor.project, baseline);
}

#[test]
fn annotation_command_kind_unknown_fields_and_invalid_values_are_rejected() {
    let mut editor = Editor::new(Project::default());
    let before = editor.project.clone();
    let mut mismatch = geometries()[0].clone();
    mismatch["spec"]["geometry"] = geometries()[1]["spec"]["geometry"].clone();
    assert!(create(vec![mismatch]).lower(&editor).is_err());
    for (index, field, value) in [
        (0, "end", json!({"x":0.,"y":3.})),
        (2, "radius_m", json!(0.)),
        (3, "end_angle_degrees", json!(350.)),
        (4, "text", json!("  ")),
    ] {
        let mut invalid = geometries()[index].clone();
        invalid["spec"]["geometry"][field] = value;
        assert!(create(vec![invalid]).lower(&editor).is_err());
    }
    let mut invalid = geometries()[0].clone();
    invalid["spec"]["length_decimals"] = json!(7);
    assert!(create(vec![invalid]).lower(&editor).is_err());
    let mut invalid = geometries()[0].clone();
    invalid["spec"]["geometry"]["value"] = json!(99.);
    assert!(serde_json::from_value::<Geometry>(invalid).is_err());
    let mut invalid = geometries()[0].clone();
    invalid["spec"]["mode"] = json!("associative");
    // Associative is a real mode now: the wire value parses, but a static
    // dimension without source anchors still rejects the batch.
    assert!(create(vec![invalid]).lower(&editor).is_err());
    let mut invalid = geometries()[0].clone();
    invalid["style"]["fill_rgb"] = json!([255, 0, 0]);
    assert!(create(vec![invalid]).lower(&editor).is_err());
    assert_eq!(editor.project, before);
    commit(&mut editor, &create(geometries()), "annotation-original");
    let id = editor.project.elements[0].id;
    assert!(update(id, geometries()[1].clone()).lower(&editor).is_err());
    assert!(
        update(
            id,
            json!({"type":"text","position":{"x":0.,"y":0.},"text":"replacement","height":0.25})
        )
        .lower(&editor)
        .is_err()
    );
}

#[test]
fn annotation_discovery_schema_constrains_each_command_and_discovered_path_matches() {
    let editor = Editor::new(Project::default());
    for mut geometry in geometries() {
        let name = geometry
            .as_object_mut()
            .unwrap()
            .remove("type")
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned();
        let contract = describe(&name).unwrap();
        assert_eq!(contract["units"]["text_height_m"], "model m");
        assert!(
            contract["semantics"]
                .as_str()
                .unwrap()
                .contains("mode=static")
        );
        let expected_kind = geometry["spec"]["geometry"]["kind"].clone();
        assert_eq!(
            contract["parameters_schema"]["allOf"][0]["properties"]["spec"]["allOf"][1]["properties"]
                ["geometry"]["properties"]["kind"]["const"],
            expected_kind
        );
        let discovered:DiscoveredBatch=serde_json::from_value(json!({"version":1,"creates":[{"name":"via_discovery","story":0,"layer":1,"material":"plaster","geometry":{"command":name,"parameters":geometry}}]})).unwrap();
        assert!(discovered.resolve().unwrap().lower(&editor).is_ok());
    }
}

#[test]
fn annotation_format49_stacks_on_railing48_and_publication47_without_promoting_old_projects() {
    let mut content = Editor::new(Project::default());
    let line:NativeBatch=serde_json::from_value(json!({"version":1,"creates":[{"name":"published-line","story":0,"layer":0,"material":"plaster","geometry":{"type":"line","start":{"x":0.,"y":0.},"end":{"x":2.,"y":0.}}}]})).unwrap();
    commit(&mut content, &line, "view-content");
    let mut project = content.project;
    project.drawings = openarchi_core::publication::apply(
        &project,
        &openarchi_core::publication::Edit::CreateView {
            name: "标注图".into(),
            story: 0,
            worksheet: None,
            crop_m: [-2., -2., 25., 8.],
            scale: 100,
        },
    )
    .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&JsonAdapter.export(&project).unwrap()).unwrap()["schema_version"],
        47
    );
    let mut editor = Editor::new(project);
    let railing:NativeBatch=serde_json::from_value(json!({"version":1,"creates":[{"name":"guard","story":0,"layer":1,"material":"plaster","geometry":{"type":"railing","spec":openarchi_core::railing::RailingSpec::default()}}]})).unwrap();
    commit(&mut editor, &railing, "base-railing");
    let bytes = JsonAdapter.export(&editor.project).unwrap();
    let mut wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["schema_version"], 48);
    wire["schema_version"] = json!(49);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&wire).unwrap())
            .is_err()
    );
    commit(&mut editor, &create(geometries()), "combined-annotations");
    let bytes = JsonAdapter.export(&editor.project).unwrap();
    let mut wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["schema_version"], 49);
    assert_eq!(JsonAdapter.import(&bytes).unwrap(), editor.project);
    wire["schema_version"] = json!(48);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&wire).unwrap())
            .is_err()
    );
}

#[test]
fn annotation_text_and_leader_have_separate_selection_geometry() {
    use openarchi_core::annotation::{AnnotationGeometry, AnnotationSpec};
    use openarchi_core::drafting::{DraftingGeometry, DraftingSpec};
    use openarchi_core::model::Point;
    let spec = DraftingSpec {
        geometry: DraftingGeometry::Annotation {
            spec: AnnotationSpec {
                geometry: AnnotationGeometry::Label {
                    anchor: Point::new(0., 0.),
                    position: Point::new(10., 10.),
                    text: "Note".into(),
                },
                ..Default::default()
            },
        },
        style: Default::default(),
        source_identity: None,
    };
    let snapshot = spec.snapshot(0.).unwrap();
    let mut filled_annotation = spec.clone();
    filled_annotation.style.fill_rgb = Some([255, 0, 0]);
    assert!(
        filled_annotation.validate().is_err(),
        "Model validation must match the typed command's line-only annotation contract"
    );
    assert_eq!(snapshot.text_runs[0].text, "Note");
    assert!(
        snapshot.plan_triangles.is_empty(),
        "Text boxes are never fill geometry"
    );
    assert!(snapshot.hit(Point::new(10.2, 10.1), 0.001));
    assert!(snapshot.hit(Point::new(5., 5.), 0.001));
    assert!(!snapshot.hit(Point::new(9., 1.), 0.001));
    let small_text_region = [
        Point::new(10.1, 10.1),
        Point::new(10.15, 10.1),
        Point::new(10.15, 10.15),
        Point::new(10.1, 10.15),
    ];
    assert!(snapshot.intersects_polygon(&small_text_region));
    let only_anchors = [
        Point::new(-1., -1.),
        Point::new(10.1, -1.),
        Point::new(10.1, 10.1),
        Point::new(-1., 10.1),
    ];
    assert!(
        !snapshot.fully_inside_polygon(&only_anchors),
        "Selection must include full text bounds"
    );
}

use openarchi_core::{
    automation_registry::{DiscoveredBatch, Geometry, NativeBatch, describe},
    drafting::DraftingGeometry,
    editor::Editor,
    model::{ModelAdapter, Point, Project, Shape},
    spline::{CubicSegment, SplineBasis, SplineSpec},
    storage::JsonAdapter,
};
use serde_json::{Value, json};

fn geometry(spec: &SplineSpec) -> Value {
    json!({"type":"spline","spec":spec,"style":{"line_rgb":[20,80,140],"line_width_mm":0.18}})
}
fn create(geometry: Value) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"creates":[{"name":"curve","story":0,"layer":0,"material":"plaster","geometry":geometry}]})).unwrap()
}
fn update(id: u64, geometry: Value) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"edits":[{"operation":"update","target":{"kind":"existing","value":id},"geometry":geometry}]})).unwrap()
}
fn commit(editor: &mut Editor, batch: &NativeBatch, request: &str) {
    let before = editor.project.clone();
    let history = editor.undo.len();
    let prepared = editor
        .prepare_batch_change(editor.revision, &batch.lower(editor).unwrap())
        .unwrap();
    assert_eq!(editor.project, before);
    assert_eq!(editor.undo.len(), history);
    editor.commit_change(request, &prepared).unwrap();
}
fn spec(shape: &Shape) -> &SplineSpec {
    let Shape::Drafting { spec } = shape else {
        panic!("not drafting")
    };
    let DraftingGeometry::Spline { spec } = &spec.geometry else {
        panic!("not spline")
    };
    spec
}
fn roundtrip(project: &Project, version: u32) -> Value {
    let saved = JsonAdapter.export(project).unwrap();
    let wire: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(wire["schema_version"], version);
    assert_eq!(JsonAdapter.import(&saved).unwrap(), *project);
    wire
}

#[test]
fn spline_parameters_update_history_and_native_roundtrip_are_authoritative() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let original = SplineSpec::default();
    commit(&mut editor, &create(geometry(&original)), "spline-create");
    assert_eq!(editor.project.elements.len(), 1);
    let element = &editor.project.elements[0];
    let id = element.id;
    assert_eq!(element.kind(), "Spline");
    assert_eq!(spec(&element.shape), &original);
    assert_eq!(
        spec(&element.shape).segments[0].evaluate(0.5).unwrap(),
        Point::new(1.5, 1.5)
    );
    let mut altered = original.clone();
    altered.segments[0].control1.y = 4.;
    altered.segments[0].control2.y = 4.;
    commit(
        &mut editor,
        &update(id, json!({"type":"spline","spec":altered})),
        "spline-update",
    );
    let element = &editor.project.elements[0];
    assert_eq!(element.id, id);
    assert_eq!(spec(&element.shape), &altered);
    assert_eq!(
        spec(&element.shape).segments[0].evaluate(0.5).unwrap(),
        Point::new(1.5, 3.)
    );
    let Shape::Drafting { spec: drafting } = &element.shape else {
        panic!()
    };
    assert_eq!(drafting.style.line_rgb, [20, 80, 140]);
    assert_eq!(drafting.style.line_width_mm, 0.18);
    let wire = roundtrip(&editor.project, 50);
    let saved_spec = &wire["elements"][0]["shape"]["spec"];
    assert!(saved_spec.get("plan_path").is_none());
    assert!(saved_spec["geometry"]["spec"].get("length_m").is_none());
    assert_eq!(
        saved_spec["geometry"]["spec"],
        serde_json::to_value(&altered).unwrap()
    );
    editor.undo();
    assert_eq!(spec(&editor.project.elements[0].shape), &original);
    editor.redo();
    assert_eq!(spec(&editor.project.elements[0].shape), &altered);
    editor.undo();
    editor.undo();
    assert_eq!(editor.project, baseline);
}

#[test]
fn spline_refuses_invalid_controls_unknown_fields_cross_subtypes_and_derivation_budget() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let original = SplineSpec::default();
    let mut invalid = original.clone();
    invalid.closed = true;
    assert!(create(geometry(&invalid)).lower(&editor).is_err());
    invalid = original.clone();
    invalid.segments.push(original.segments[0]);
    assert!(create(geometry(&invalid)).lower(&editor).is_err());
    invalid = original.clone();
    invalid.segments[0] = CubicSegment {
        start: Point::default(),
        control1: Point::default(),
        control2: Point::default(),
        end: Point::default(),
    };
    assert!(create(geometry(&invalid)).lower(&editor).is_err());
    invalid = original.clone();
    invalid.segments[0].control1.x = 100000.;
    assert!(create(geometry(&invalid)).lower(&editor).is_err());
    for field in ["z", "weight"] {
        let mut wire = geometry(&original);
        wire["spec"]["segments"][0]["start"][field] = json!(1.);
        assert!(serde_json::from_value::<Geometry>(wire).is_err());
    }
    let mut wire = geometry(&original);
    wire["spec"]["basis"] = json!("nurbs");
    assert!(serde_json::from_value::<Geometry>(wire).is_err());
    let mut wire = geometry(&original);
    wire["style"]["fill_rgb"] = json!([255, 0, 0]);
    assert!(create(wire).lower(&editor).is_err());
    let costly = SplineSpec {
        basis: SplineBasis::CubicBezier,
        closed: true,
        segments: vec![
            CubicSegment {
                start: Point::default(),
                control1: Point::new(90000., 90000.),
                control2: Point::new(-90000., 90000.),
                end: Point::default()
            };
            128
        ],
    };
    assert!(costly.validate().is_ok());
    assert!(
        create(geometry(&costly))
            .lower(&editor)
            .unwrap_err()
            .contains("budget")
    );
    assert_eq!(editor.project, baseline);
    assert!(editor.undo.is_empty());
    commit(&mut editor, &create(geometry(&original)), "curve");
    let id = editor.project.elements[0].id;
    let line = json!({"type":"line","start":{"x":0.,"y":0.},"end":{"x":2.,"y":0.}});
    assert!(update(id, line.clone()).lower(&editor).is_err());
    commit(&mut editor, &create(line), "line");
    let id = editor.project.elements[1].id;
    assert!(update(id, geometry(&original)).lower(&editor).is_err());
}

#[test]
fn spline_discovery_exposes_control_schema_and_same_typed_lowering() {
    let editor = Editor::new(Project::default());
    let contract = describe("spline").unwrap();
    assert_eq!(contract["limits"]["segments"], json!([1, 128]));
    assert_eq!(contract["limits"]["derived_points"], 8192);
    assert!(
        contract["semantics"]
            .as_str()
            .unwrap()
            .contains("not exact arc length or a certified interval")
    );
    let schemas = contract["parameters_schema"].to_string();
    for field in [
        "cubic_bezier",
        "segments",
        "control1",
        "control2",
        "closed",
        "additionalProperties",
    ] {
        assert!(schemas.contains(field), "missing {field}");
    }
    let mut parameters = geometry(&SplineSpec::default());
    parameters.as_object_mut().unwrap().remove("type");
    let discovered: DiscoveredBatch = serde_json::from_value(json!({"version":1,"creates":[{"name":"discovered_curve","story":0,"layer":0,"material":"plaster","geometry":{"command":"spline","parameters":parameters}}]})).unwrap();
    assert!(discovered.resolve().unwrap().lower(&editor).is_ok());
}

#[test]
fn spline_format50_stacks_on_real_publication_railing_and_annotation() {
    let mut editor = Editor::new(Project::default());
    commit(
        &mut editor,
        &create(json!({"type":"line","start":{"x":0.,"y":0.},"end":{"x":2.,"y":0.}})),
        "view-content",
    );
    let mut project = editor.project;
    project.drawings = openarchi_core::publication::apply(
        &project,
        &openarchi_core::publication::Edit::CreateView {
            name: "样条图".into(),
            story: 0,
            worksheet: None,
            crop_m: [-2., -2., 25., 8.],
            scale: 100,
        },
    )
    .unwrap();
    roundtrip(&project, 47);
    let mut editor = Editor::new(project);
    commit(
        &mut editor,
        &create(json!({"type":"railing","spec":openarchi_core::railing::RailingSpec::default()})),
        "railing",
    );
    roundtrip(&editor.project, 48);
    commit(
        &mut editor,
        &create(
            json!({"type":"dimension","spec":openarchi_core::annotation::AnnotationSpec::default()}),
        ),
        "annotation",
    );
    let mut older = roundtrip(&editor.project, 49);
    older["schema_version"] = json!(50);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&older).unwrap())
            .is_err()
    );
    commit(
        &mut editor,
        &create(geometry(&SplineSpec::default())),
        "spline",
    );
    let mut wire = roundtrip(&editor.project, 50);
    wire["schema_version"] = json!(49);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&wire).unwrap())
            .is_err()
    );
}

#[test]
fn spline_control_handles_are_parameters_not_selectable_curve_ink() {
    let spec = openarchi_core::drafting::DraftingSpec {
        geometry: DraftingGeometry::Spline {
            spec: SplineSpec::default(),
        },
        style: Default::default(),
        source_identity: None,
    };
    let g = spec.snapshot(0.).unwrap();
    assert!(g.hit(Point::new(1.5, 1.5), 0.001));
    assert!(
        !g.hit(Point::new(1., 2.), 0.001),
        "Off-curve control handles must not count as visible curve"
    );
    assert!(g.plan_triangles.is_empty());
    assert!(g.text_runs.is_empty());
}

use openarchi_core::{
    automation_registry::{DiscoveredBatch, Geometry, NativeBatch, describe},
    drafting::DraftingGeometry,
    editor::Editor,
    grid_element::{GridElementSpec, GridLinePattern},
    model::{ModelAdapter, Point, Project, Shape},
    storage::JsonAdapter,
};
use serde_json::{Value, json};

fn geometry(spec: &GridElementSpec) -> Value {
    json!({"type":"grid_element","spec":spec,"style":{"line_rgb":[20,80,140],"line_width_mm":0.18}})
}
fn create(geometry: Value) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"creates":[{"name":"grid","story":0,"layer":0,"material":"plaster","geometry":geometry}]})).unwrap()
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
fn spec(shape: &Shape) -> &GridElementSpec {
    let Shape::Drafting { spec } = shape else {
        panic!("not drafting")
    };
    let DraftingGeometry::GridElement { spec } = &spec.geometry else {
        panic!("not grid element")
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
fn grid_is_single_typed_element_with_real_markers_and_parameter_history() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let original = GridElementSpec {
        end: Point::new(3., 4.),
        radius_m: 0.5,
        label: "轴1".into(),
        ..Default::default()
    };
    commit(&mut editor, &create(geometry(&original)), "grid-create");
    assert_eq!(editor.project.elements.len(), 1);
    let element = &editor.project.elements[0];
    let id = element.id;
    assert_eq!(element.kind(), "Grid Element");
    assert_eq!(spec(&element.shape), &original);
    let derived = spec(&element.shape).snapshot().unwrap();
    assert_eq!(derived.baseline_length_m, 5.);
    assert_eq!(derived.visible_axis_length_m, 4.);
    assert_eq!(
        derived.plan_paths[0],
        vec![Point::new(0.3, 0.4), Point::new(2.7, 3.6)]
    );
    assert_eq!(derived.text_runs.len(), 2);
    assert_eq!(derived.text_runs[0].center, original.start);
    assert_eq!(derived.text_runs[1].center, original.end);
    assert_eq!(derived.text_runs[1].text, "轴1");
    let mut altered = original.clone();
    altered.marker_start = false;
    altered.label = "WWW".into();
    altered.end = Point::new(6., 8.);
    commit(
        &mut editor,
        &update(id, json!({"type":"grid_element","spec":altered})),
        "grid-update",
    );
    let element = &editor.project.elements[0];
    assert_eq!(element.id, id);
    assert_eq!(spec(&element.shape), &altered);
    let derived = spec(&element.shape).snapshot().unwrap();
    assert_eq!(derived.visible_axis_length_m, 9.5);
    assert_eq!(derived.text_runs.len(), 1);
    assert_eq!(derived.text_runs[0].center, Point::new(6., 8.));
    let Shape::Drafting { spec: drafting } = &element.shape else {
        panic!()
    };
    assert_eq!(drafting.style.line_rgb, [20, 80, 140]);
    assert_eq!(drafting.style.line_width_mm, 0.18);
    let wire = roundtrip(&editor.project, 51);
    assert_eq!(
        wire["elements"][0]["shape"]["spec"]["geometry"]["spec"],
        serde_json::to_value(&altered).unwrap()
    );
    assert!(
        wire["elements"][0]["shape"]["spec"]
            .get("plan_paths")
            .is_none()
    );
    assert_eq!(editor.project.grid_settings, baseline.grid_settings);
    editor.undo();
    assert_eq!(spec(&editor.project.elements[0].shape), &original);
    editor.redo();
    assert_eq!(spec(&editor.project.elements[0].shape), &altered);
    editor.undo();
    editor.undo();
    assert_eq!(editor.project, baseline);
}

#[test]
fn duplicate_labels_and_all_marker_modes_preserve_global_snap_grid() {
    let mut editor = Editor::new(Project::default());
    let global_grid = editor.project.grid_settings.clone();
    for (index, (start, end)) in [(true, true), (true, false), (false, true), (false, false)]
        .into_iter()
        .enumerate()
    {
        let authored = GridElementSpec {
            marker_start: start,
            marker_end: end,
            ..Default::default()
        };
        commit(
            &mut editor,
            &create(geometry(&authored)),
            &format!("grid-mode-{index}"),
        );
        let derived = spec(&editor.project.elements[index].shape)
            .snapshot()
            .unwrap();
        let count = usize::from(start) + usize::from(end);
        assert_eq!(derived.visible_marker_count, count);
        assert_eq!(derived.plan_paths.len(), 1 + count);
        assert_eq!(derived.text_runs.len(), count);
    }
    assert_eq!(editor.project.elements.len(), 4);
    assert!(
        editor
            .project
            .elements
            .iter()
            .all(|e| spec(&e.shape).label == "A")
    );
    let mut ids = editor
        .project
        .elements
        .iter()
        .map(|e| e.id)
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 4);
    assert_eq!(editor.project.grid_settings, global_grid);
    roundtrip(&editor.project, 51);
}

#[test]
fn grid_refuses_invalid_labels_geometry_fill_unknown_fields_and_cross_subtypes() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    for authored in [
        GridElementSpec {
            label: " \n".into(),
            ..Default::default()
        },
        GridElementSpec {
            label: "轴".repeat(33),
            ..Default::default()
        },
        GridElementSpec {
            end: Point::new(0.6, 0.),
            ..Default::default()
        },
        GridElementSpec {
            radius_m: 0.,
            ..Default::default()
        },
        GridElementSpec {
            text_height_m: 101.,
            ..Default::default()
        },
        GridElementSpec {
            start: Point::new(99999.9, 0.),
            end: Point::new(99990., 0.),
            ..Default::default()
        },
    ] {
        assert!(create(geometry(&authored)).lower(&editor).is_err());
    }
    let mut bad = geometry(&GridElementSpec::default());
    bad["style"]["fill_rgb"] = json!([1, 2, 3]);
    assert!(create(bad).lower(&editor).is_err());
    let mut bad = geometry(&GridElementSpec::default());
    bad["spec"]["line_pattern"] = json!("dotted");
    assert!(serde_json::from_value::<Geometry>(bad).is_err());
    let dash_dot = geometry(&GridElementSpec {
        line_pattern: GridLinePattern::DashDot,
        ..Default::default()
    });
    assert!(serde_json::from_value::<Geometry>(dash_dot).is_ok());
    let mut bad = geometry(&GridElementSpec::default());
    bad["spec"]["start"]["z"] = json!(1.);
    assert!(serde_json::from_value::<Geometry>(bad).is_err());
    let mut bad = geometry(&GridElementSpec::default());
    bad["spec"]["auto_number"] = json!(true);
    assert!(serde_json::from_value::<Geometry>(bad).is_err());
    assert_eq!(editor.project, baseline);
    assert!(editor.undo.is_empty());
    commit(
        &mut editor,
        &create(geometry(&GridElementSpec::default())),
        "grid",
    );
    let line = json!({"type":"line","start":{"x":0.,"y":0.},"end":{"x":2.,"y":0.}});
    assert!(
        update(editor.project.elements[0].id, line.clone())
            .lower(&editor)
            .is_err()
    );
    commit(&mut editor, &create(line), "line");
    assert!(
        update(
            editor.project.elements[1].id,
            geometry(&GridElementSpec::default())
        )
        .lower(&editor)
        .is_err()
    );
}

#[test]
fn grid_discovery_and_version51_preserve_mixed_version_chain() {
    let contract = describe("grid_element").unwrap();
    assert_eq!(contract["units"]["radius_m"], "model m");
    assert_eq!(contract["limits"]["label_characters"], 32);
    assert!(
        contract["semantics"]
            .as_str()
            .unwrap()
            .contains("Duplicate labels are allowed")
    );
    let schema = contract["parameters_schema"].to_string();
    for field in [
        "solid",
        "dash_dot",
        "marker_start",
        "marker_end",
        "radius_m",
        "text_height_m",
        "additionalProperties",
    ] {
        assert!(schema.contains(field));
    }
    let mut parameters = geometry(&GridElementSpec::default());
    parameters.as_object_mut().unwrap().remove("type");
    let discovered:DiscoveredBatch=serde_json::from_value(json!({"version":1,"creates":[{"name":"discovered_grid","story":0,"layer":0,"material":"plaster","geometry":{"command":"grid_element","parameters":parameters}}]})).unwrap();
    assert!(
        discovered
            .resolve()
            .unwrap()
            .lower(&Editor::new(Project::default()))
            .is_ok()
    );
    let mut editor = Editor::new(Project::default());
    commit(
        &mut editor,
        &create(json!({"type":"line","start":{"x":0.,"y":0.},"end":{"x":8.,"y":0.}})),
        "view-line",
    );
    let mut project = editor.project;
    project.drawings = openarchi_core::publication::apply(
        &project,
        &openarchi_core::publication::Edit::CreateView {
            name: "轴网图".into(),
            story: 0,
            worksheet: None,
            crop_m: [-2., -2., 25., 8.],
            scale: 100,
        },
    )
    .unwrap();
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
    ] {
        commit(
            &mut editor,
            &create(json!({"type":command,"spec":spec})),
            command,
        );
        roundtrip(&editor.project, version);
    }
    let mut old = roundtrip(&editor.project, 50);
    old["schema_version"] = json!(51);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&old).unwrap())
            .is_err()
    );
    commit(
        &mut editor,
        &create(geometry(&GridElementSpec::default())),
        "grid",
    );
    let mut wire = roundtrip(&editor.project, 51);
    wire["schema_version"] = json!(50);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&wire).unwrap())
            .is_err()
    );
}

#[test]
fn grid_labels_are_centered_derived_runs_and_model_rejects_text_overflow() {
    use openarchi_core::drafting::{DraftingGeometry, DraftingSpec};
    let mut grid = GridElementSpec::default();
    let spec = DraftingSpec {
        geometry: DraftingGeometry::GridElement { spec: grid.clone() },
        style: Default::default(),
        source_identity: None,
    };
    let g = spec.snapshot(0.).unwrap();
    assert_eq!(g.text_runs.len(), 2);
    assert!(
        g.text_runs
            .iter()
            .all(|r| r.anchor == openarchi_core::annotation::TextAnchor::Center)
    );
    assert_eq!(g.text_runs[0].position, grid.start);
    assert_eq!(g.text_runs[1].position, grid.end);
    assert!(g.plan_triangles.is_empty());
    grid.start = Point::new(99990., 0.);
    grid.end = Point::new(99998., 0.);
    grid.label = "W".repeat(32);
    grid.text_height_m = 100.;
    assert!(
        grid.snapshot().is_ok(),
        "Pure grid geometry fits; full text layout must be checked by Drafting"
    );
    let spec = DraftingSpec {
        geometry: DraftingGeometry::GridElement { spec: grid },
        style: Default::default(),
        source_identity: None,
    };
    assert!(spec.snapshot(0.).is_err());
}

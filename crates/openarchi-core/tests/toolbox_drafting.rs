use openarchi_core::{
    automation_registry::{DiscoveredBatch, NativeBatch, describe},
    drafting::DraftingGeometry,
    editor::Editor,
    model::{ModelAdapter, Project, Shape},
    storage::JsonAdapter,
};
use serde_json::{Value, json};

fn point(x: f64, y: f64) -> Value {
    json!({"x":x,"y":y})
}
fn geometries() -> Vec<Value> {
    vec![
        json!({"type":"text","position":point(1.,2.),"text":"栏杆说明\n长度以米计","height":0.25,"angle_degrees":30.,"width_factor":0.8}),
        json!({"type":"line","start":point(0.,0.),"end":point(3.,4.)}),
        json!({"type":"arc","center":point(10.,0.),"radius":2.,"start_angle_degrees":0.,"sweep_degrees":-270.}),
        json!({"type":"circle","center":point(20.,5.),"radius":3.}),
        json!({"type":"fill","outline":[point(0.,10.),point(5.,10.),point(5.,15.),point(0.,15.)],"holes":[[point(1.,11.),point(2.,11.),point(2.,12.),point(1.,12.)]]}),
        json!({"type":"hotspot","position":point(30.,8.)}),
    ]
}
fn create(geometries: Vec<Value>) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"creates":geometries.into_iter().enumerate().map(|(i,geometry)|json!({"name":format!("item_{i}"),"story":0,"layer":1,"material":"plaster","geometry":geometry})).collect::<Vec<_>>()})).unwrap()
}
fn commit(editor: &mut Editor, request: &NativeBatch, id: &str) {
    let raw = request.lower(editor).unwrap();
    let before = editor.project.clone();
    let undo = editor.undo.len();
    let prepared = editor.prepare_batch_change(editor.revision, &raw).unwrap();
    assert_eq!(editor.project, before);
    assert_eq!(editor.undo.len(), undo);
    editor.commit_change(id, &prepared).unwrap();
}
fn update(id: u64, geometry: Value) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"edits":[{"operation":"update","target":{"kind":"existing","value":id},"geometry":geometry}]})).unwrap()
}

#[test]
fn six_tools_create_exact_geometry_in_one_shared_transaction_and_native_roundtrip() {
    let mut editor = Editor::new(Project::default());
    let before = editor.project.clone();
    commit(&mut editor, &create(geometries()), "toolbox-create");
    assert_eq!(editor.undo.len(), 1);
    assert_eq!(editor.project.elements.len(), 6);
    let specs = editor
        .project
        .elements
        .iter()
        .map(|e| match &e.shape {
            Shape::Drafting { spec } => spec,
            _ => panic!("toolbox command changed native type"),
        })
        .collect::<Vec<_>>();
    assert!(
        matches!(&specs[0].geometry, DraftingGeometry::Text { text,height,angle_degrees,width_factor,.. } if text == "栏杆说明\n长度以米计" && *height == 0.25 && *angle_degrees == 30. && *width_factor == 0.8)
    );
    assert!((specs[1].snapshot(0.).unwrap().length_m - 5.).abs() < 1e-10);
    assert!((specs[2].snapshot(0.).unwrap().length_m - 3. * std::f64::consts::PI).abs() < 1e-8);
    let DraftingGeometry::Path { points, arcs } = &specs[3].geometry else {
        panic!()
    };
    assert_eq!(points.len(), 5);
    assert_eq!(points.first(), points.last());
    assert_eq!(arcs.len(), 4);
    assert!(
        arcs.iter()
            .all(|a| a.is_some_and(|a| a.radius == 3. && !a.clockwise && !a.large_arc))
    );
    let circle = specs[3].snapshot(0.).unwrap();
    assert!((circle.length_m - 6. * std::f64::consts::PI).abs() < 1e-8);
    assert!((circle.bounds[0].x - 17.).abs() < 1e-8);
    assert!((circle.bounds[1].y - 8.).abs() < 1e-8);
    assert!((specs[4].snapshot(0.).unwrap().area_m2 - 24.).abs() < 1e-10);
    let bytes = JsonAdapter.export(&editor.project).unwrap();
    let restored = JsonAdapter.import(&bytes).unwrap();
    assert_eq!(restored, editor.project);
    editor.undo();
    assert_eq!(editor.project, before);
    editor.redo();
    assert_eq!(editor.project, restored);
}

#[test]
fn update_preserves_identity_style_provenance_and_refuses_tool_subtype_conversion() {
    let mut editor = Editor::new(Project::default());
    let mut input = geometries();
    input[0]["style"] = json!({"line_rgb":[12,34,56],"line_width_mm":0.35});
    commit(&mut editor, &create(input), "toolbox-update-base");
    let text_id = editor.project.elements[0].id;
    if let Shape::Drafting { spec } = &mut editor.project.elements[0].shape {
        spec.source_identity = Some("original-drawing:A1".into());
    }
    let before = editor.project.elements[0].clone();
    let mut geometry = geometries()[0].clone();
    geometry["text"] = json!("已修改");
    geometry["height"] = json!(0.5);
    commit(
        &mut editor,
        &update(text_id, geometry),
        "toolbox-update-text",
    );
    let after = &editor.project.elements[0];
    assert_eq!(
        (after.id, &after.name, after.story, after.layer),
        (before.id, &before.name, before.story, before.layer)
    );
    let (Shape::Drafting { spec: a }, Shape::Drafting { spec: b }) = (&after.shape, &before.shape)
    else {
        panic!()
    };
    assert_eq!(a.style, b.style);
    assert_eq!(a.source_identity, b.source_identity);
    assert!(
        matches!(&a.geometry,DraftingGeometry::Text { text,height,.. } if text == "已修改" && *height == 0.5)
    );
    let baseline = editor.project.clone();
    for (index, replacement) in [(0, 1), (1, 2), (2, 3), (3, 1), (4, 5), (5, 0)] {
        let id = editor.project.elements[index].id;
        assert!(
            update(id, geometries()[replacement].clone())
                .lower(&editor)
                .is_err()
        );
        assert_eq!(editor.project, baseline);
    }
    let mut circle = geometries()[3].clone();
    circle["radius"] = json!(4.);
    let circle_id = editor.project.elements[3].id;
    commit(
        &mut editor,
        &update(circle_id, circle),
        "toolbox-update-circle",
    );
    let Shape::Drafting { spec } = &editor.project.elements[3].shape else {
        panic!()
    };
    assert!((spec.snapshot(0.).unwrap().length_m - 8. * std::f64::consts::PI).abs() < 1e-8);
}

#[test]
fn invalid_inputs_and_unknown_fields_reject_without_ids_or_history() {
    let editor = Editor::new(Project::default());
    let before = editor.project.clone();
    let mut cases = vec![
        json!({"type":"text","position":point(0.,0.),"text":"","height":0.2}),
        json!({"type":"text","position":point(0.,0.),"text":"x","height":-0.2}),
        json!({"type":"line","start":point(0.,0.),"end":point(0.,0.)}),
        json!({"type":"arc","center":point(0.,0.),"radius":2.,"start_angle_degrees":0.,"sweep_degrees":360.}),
        json!({"type":"arc","center":point(0.,0.),"radius":2.,"start_angle_degrees":0.,"sweep_degrees":0.}),
        json!({"type":"circle","center":point(0.,0.),"radius":-1.}),
        json!({"type":"fill","outline":[point(0.,0.),point(2.,2.),point(0.,2.),point(2.,0.)]}),
        json!({"type":"hotspot","position":point(1e13,0.)}),
    ];
    let mut style = geometries()[1].clone();
    style["style"] = json!({"line_rgb":[0,0,0],"line_width_mm":-1.});
    cases.push(style);
    for geometry in cases {
        assert!(create(vec![geometry]).lower(&editor).is_err());
        assert_eq!(editor.project, before);
        assert!(editor.undo.is_empty());
    }
    let mut geometry = geometries()[0].clone();
    geometry["font_size_mm"] = json!(2.5);
    assert!(
        serde_json::from_value::<openarchi_core::automation_registry::Geometry>(geometry).is_err()
    );
    let mut geometry = geometries()[1].clone();
    geometry["style"] = json!({"line_rgb":[0,0,0],"line_width_mm":0.13,"unknown":1});
    assert!(
        serde_json::from_value::<openarchi_core::automation_registry::Geometry>(geometry).is_err()
    );
}

#[test]
fn discovered_commands_share_native_inputs_units_and_transactions() {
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
        assert_eq!(contract["units"]["length"], "m");
        assert_eq!(contract["units"]["angle"], "degrees");
        assert_eq!(contract["units"]["line_width_mm"], "paper mm");
        assert!(
            contract["parameters_schema"]["allOf"][0]["properties"]
                .get("type")
                .is_none()
        );
        let discovered: DiscoveredBatch = serde_json::from_value(json!({"version":1,"creates":[{"name":"discovered","story":0,"layer":1,"material":"plaster","geometry":{"command":name,"parameters":geometry}}]})).unwrap();
        let native = discovered.resolve().unwrap();
        let raw = native.lower(&editor).unwrap();
        assert!(matches!(
            raw.creates[0].template.element.shape,
            Shape::Drafting { .. }
        ));
        editor.prepare_batch_change(editor.revision, &raw).unwrap();
    }
}

#[test]
fn worksheet_scope_and_other_subtype_updates_use_existing_element_state() {
    let mut project = Project::default();
    project
        .drawings
        .worksheets
        .push(openarchi_core::drawings::Worksheet {
            id: 1,
            name: "工作表".into(),
        });
    project.plan_options.active_worksheet = Some(1);
    let mut editor = Editor::new(project);
    commit(&mut editor, &create(geometries()), "toolbox-sheet-create");
    assert!(
        editor
            .project
            .elements
            .iter()
            .all(|e| e.worksheet == Some(1))
    );
    let ids: Vec<_> = editor.project.elements.iter().map(|e| e.id).collect();
    let mut values = geometries();
    values[1]["end"] = point(6., 8.);
    values[2]["sweep_degrees"] = json!(90.);
    values[4]["holes"] = json!([]);
    values[5]["position"] = point(40., 9.);
    let edits = [1, 2, 4, 5].into_iter().map(|i| json!({
        "operation":"update","target":{"kind":"existing","value":ids[i]},"geometry":values[i],
    })).collect::<Vec<_>>();
    let request: NativeBatch = serde_json::from_value(json!({"version":1,"edits":edits})).unwrap();
    commit(&mut editor, &request, "toolbox-sheet-update");
    assert!(
        editor
            .project
            .elements
            .iter()
            .all(|e| e.worksheet == Some(1))
    );
    for (index, expected_length, expected_area) in
        [(1, 10., 0.), (2, std::f64::consts::PI, 0.), (4, 20., 25.)]
    {
        let Shape::Drafting { spec } = &editor.project.elements[index].shape else {
            panic!()
        };
        let snapshot = spec.snapshot(0.).unwrap();
        assert!((snapshot.length_m - expected_length).abs() < 1e-8);
        assert!((snapshot.area_m2 - expected_area).abs() < 1e-8);
    }
    assert!(
        matches!(&editor.project.elements[5].shape, Shape::Drafting { spec } if matches!(spec.geometry, DraftingGeometry::Point { position } if position.x == 40. && position.y == 9.))
    );
}

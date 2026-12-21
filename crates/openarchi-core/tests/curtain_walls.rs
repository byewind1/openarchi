use glam::DVec3;
use openarchi_core::{
    automation_registry::NativeBatch,
    curtain_wall::{self, CurtainWallSpec, FrameSection},
    derivation_cache::{GeometrySource, NominalMeasure},
    editor::Editor,
    model::{ModelAdapter, Point, Project, Shape},
    storage::JsonAdapter,
};
use serde_json::{Value, json};

fn batch(spec: CurtainWallSpec) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"creates":[{"name":"cw","story":0,"layer":1,"material":"concrete","geometry":{"type":"curtain_wall","spec":spec}}]})).unwrap()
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
fn curtain_wall_is_one_typed_element_with_update_undo_and_format54_roundtrip() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let spec = CurtainWallSpec::default();
    commit(&mut editor, &batch(spec.clone()), "cw-create");
    assert_eq!(editor.project.elements.len(), 1);
    let element = &editor.project.elements[0];
    let id = element.id;
    assert_eq!(element.kind(), "Curtain Wall");
    assert!(matches!(&element.shape, Shape::CurtainWall { spec: actual } if actual == &spec));
    assert_eq!(editor.undo.len(), 1);

    let altered = CurtainWallSpec {
        start: Point::new(1., 2.),
        end: Point::new(1., 10.),
        bottom_offset: 0.4,
        height: 4.0,
        column_count: 4,
        row_count: 3,
        boundary_frame: FrameSection {
            width_m: 0.08,
            depth_m: 0.18,
        },
        mullion: FrameSection {
            width_m: 0.06,
            depth_m: 0.14,
        },
        transom: FrameSection {
            width_m: 0.05,
            depth_m: 0.14,
        },
        panel_thickness_m: 0.012,
        ..Default::default()
    };
    let update: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "edits": [{
            "operation": "update",
            "target": {"kind": "existing", "value": id},
            "geometry": {"type": "curtain_wall", "spec": altered}
        }]
    }))
    .unwrap();
    commit(&mut editor, &update, "cw-update");
    assert_eq!(editor.project.elements[0].id, id);
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::CurtainWall { spec: actual } if actual == &altered)
    );

    let saved = JsonAdapter.export(&editor.project).unwrap();
    let value: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(value["schema_version"], 54);
    assert_eq!(JsonAdapter.import(&saved).unwrap(), editor.project);

    let mut downgraded = value.clone();
    downgraded["schema_version"] = json!(53);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&downgraded).unwrap())
            .is_err()
    );

    editor.undo();
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::CurtainWall { spec: actual } if actual == &spec)
    );
    editor.redo();
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::CurtainWall { spec: actual } if actual == &altered)
    );
    editor.undo();
    editor.undo();
    assert_eq!(editor.project, baseline);
    assert_ne!(
        serde_json::from_slice::<Value>(&JsonAdapter.export(&baseline).unwrap()).unwrap()["schema_version"],
        54
    );
}

#[test]
fn curtain_wall_queries_preserve_nominal_area_unknown_volume_and_ray_hit() {
    let mut editor = Editor::new(Project::default());
    let spec = CurtainWallSpec::default();
    commit(&mut editor, &batch(spec), "cw-query");
    let element = &editor.project.elements[0];
    let source =
        GeometrySource::CurtainWall(curtain_wall::derive(&editor.project, element).unwrap());
    assert_eq!(source.nominal_measure(), NominalMeasure::AreaM2(18.));
    assert_eq!(source.material_volume_m3(), None);
    assert_eq!(
        openarchi_core::geometry::element_plan_paths(&editor.project, element).len(),
        13
    );
    // Hit middle glass panel at x=3, z=0.75 from y=-2.
    let hit = source
        .ray_hit(DVec3::new(3., -2., 0.75), DVec3::Y, None, None)
        .unwrap();
    assert!(hit.is_some());
    assert!((hit.unwrap() - (2. - 0.003)).abs() < 1e-6);
    // Above wall misses.
    assert_eq!(
        source
            .ray_hit(DVec3::new(3., -2., 4.0), DVec3::Y, None, None)
            .unwrap(),
        None
    );
    let whole = [
        Point::new(-1., -1.),
        Point::new(7., -1.),
        Point::new(7., 1.),
        Point::new(-1., 1.),
    ];
    assert!(source.fully_inside_polygon(&whole).unwrap());
    let away = [
        Point::new(10., 10.),
        Point::new(12., 10.),
        Point::new(12., 12.),
        Point::new(10., 12.),
    ];
    assert!(!source.intersects_polygon(&away).unwrap());
}

#[test]
fn curtain_wall_refuses_invalid_specs_cross_type_updates_and_worksheet_scope() {
    let mut editor = Editor::new(Project::default());
    let mut bad = CurtainWallSpec::default();
    bad.panel_thickness_m = 0.25;
    assert!(batch(bad).lower(&editor).is_err());

    commit(&mut editor, &batch(CurtainWallSpec::default()), "cw-orig");
    let id = editor.project.elements[0].id;
    let wrong_type: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "edits": [{
            "operation": "update",
            "target": {"kind": "existing", "value": id},
            "geometry": {"type": "lamp", "spec": openarchi_core::lamp::LampSpec::default()}
        }]
    }))
    .unwrap();
    assert!(wrong_type.lower(&editor).is_err());

    editor
        .project
        .drawings
        .worksheets
        .push(openarchi_core::drawings::Worksheet {
            id: 1,
            name: "二维".into(),
        });
    editor.switch_worksheet(Some(1));
    assert!(batch(CurtainWallSpec::default()).lower(&editor).is_err());
}

#[test]
fn curtain_wall_format54_stacks_on_lamp53_and_rejects_false_version_claims() {
    let mut editor = Editor::new(Project::default());
    let lamp_batch: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [{
            "name": "lamp",
            "story": 0,
            "layer": 0,
            "material": "plaster",
            "geometry": {"type": "lamp", "spec": openarchi_core::lamp::LampSpec::default()}
        }]
    }))
    .unwrap();
    commit(&mut editor, &lamp_batch, "lamp-first");
    let lamp_only = JsonAdapter.export(&editor.project).unwrap();
    let mut value: Value = serde_json::from_slice(&lamp_only).unwrap();
    assert_eq!(value["schema_version"], 53);
    value["schema_version"] = json!(54);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&value).unwrap())
            .is_err()
    );

    commit(
        &mut editor,
        &batch(CurtainWallSpec::default()),
        "cw-stacked",
    );
    let combined = JsonAdapter.export(&editor.project).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&combined).unwrap()["schema_version"],
        54
    );
    assert_eq!(JsonAdapter.import(&combined).unwrap(), editor.project);
}

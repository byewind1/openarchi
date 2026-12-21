use glam::DVec3;
use openarchi_core::{
    automation_registry::NativeBatch,
    derivation_cache::{GeometrySource, NominalMeasure},
    editor::Editor,
    lamp::{self, LampFixture, LampPosition, LampSpec},
    model::{ModelAdapter, Point, Project, Shape},
    storage::JsonAdapter,
};
use serde_json::{Value, json};

fn batch(spec: LampSpec) -> NativeBatch {
    serde_json::from_value(json!({"version":1,"creates":[{"name":"pendant","story":0,"layer":1,"material":"plaster","geometry":{"type":"lamp","spec":spec}}]})).unwrap()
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
fn lamp_is_one_typed_element_with_full_parameter_update_and_format53_roundtrip() {
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let spec = LampSpec::default();
    commit(&mut editor, &batch(spec.clone()), "lamp-create");
    assert_eq!(editor.project.elements.len(), 1);
    let element = &editor.project.elements[0];
    let id = element.id;
    assert_eq!(element.kind(), "Lamp");
    assert!(matches!(&element.shape, Shape::Lamp { spec: actual } if actual == &spec));
    assert_eq!(editor.undo.len(), 1);

    let altered = LampSpec {
        position: LampPosition {
            x: 3.5,
            y: -2.0,
            z: 2.4,
        },
        rotation_degrees: 45.,
        fixture: LampFixture::LinearPendant {
            length_m: 1.8,
            width_m: 0.24,
            body_height_m: 0.16,
            suspension_m: 0.7,
            stem_diameter_m: 0.02,
            canopy_diameter_m: 0.12,
            canopy_height_m: 0.03,
        },
        light_rgb: [255, 220, 180],
        luminous_flux_lm: 1600.,
        is_on: false,
    };
    let update: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "edits": [{
            "operation": "update",
            "target": {"kind": "existing", "value": id},
            "geometry": {"type": "lamp", "spec": altered}
        }]
    }))
    .unwrap();
    commit(&mut editor, &update, "lamp-update");
    assert_eq!(editor.project.elements[0].id, id);
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::Lamp { spec: actual } if actual == &altered)
    );

    let saved = JsonAdapter.export(&editor.project).unwrap();
    let value: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(value["schema_version"], 53);
    assert_eq!(JsonAdapter.import(&saved).unwrap(), editor.project);

    let mut downgraded = value.clone();
    downgraded["schema_version"] = json!(52);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&downgraded).unwrap())
            .is_err()
    );

    editor.undo();
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::Lamp { spec: actual } if actual == &spec)
    );
    editor.redo();
    assert!(
        matches!(&editor.project.elements[0].shape, Shape::Lamp { spec: actual } if actual == &altered)
    );
    editor.undo();
    editor.undo();
    assert_eq!(editor.project, baseline);
    assert_ne!(
        serde_json::from_slice::<Value>(&JsonAdapter.export(&baseline).unwrap()).unwrap()["schema_version"],
        53
    );
}

#[test]
fn lamp_queries_keep_suspension_void_and_never_claim_net_material_volume() {
    let mut editor = Editor::new(Project::default());
    let spec = LampSpec {
        position: LampPosition {
            x: 0.,
            y: 0.,
            z: 1.,
        },
        fixture: LampFixture::LinearPendant {
            length_m: 2.,
            width_m: 0.3,
            body_height_m: 0.2,
            suspension_m: 1.,
            stem_diameter_m: 0.02,
            canopy_diameter_m: 0.12,
            canopy_height_m: 0.04,
        },
        ..Default::default()
    };
    commit(&mut editor, &batch(spec), "lamp-query");
    let element = &editor.project.elements[0];
    let source = GeometrySource::Lamp(lamp::derive(&editor.project, element).unwrap());
    assert_eq!(source.nominal_measure(), NominalMeasure::AreaM2(0.));
    assert_eq!(source.material_volume_m3(), None);
    assert_eq!(
        openarchi_core::geometry::element_plan_paths(&editor.project, element).len(),
        5
    );
    assert_eq!(
        source
            .ray_hit(DVec3::new(0., -2., 1.7), DVec3::Y, None, None)
            .unwrap(),
        None
    );
    assert!(
        source
            .ray_hit(DVec3::new(-0.6, -2., 1.7), DVec3::Y, None, None)
            .unwrap()
            .is_some()
    );
    let whole = [
        Point::new(-2., -1.),
        Point::new(2., -1.),
        Point::new(2., 1.),
        Point::new(-2., 1.),
    ];
    assert!(source.fully_inside_polygon(&whole).unwrap());
    let away = [
        Point::new(5., 5.),
        Point::new(6., 5.),
        Point::new(6., 6.),
        Point::new(5., 6.),
    ];
    assert!(!source.intersects_polygon(&away).unwrap());
}

#[test]
fn lamp_refuses_invalid_parameters_cross_type_updates_and_worksheet_scope() {
    let mut editor = Editor::new(Project::default());
    let mut invalid = LampSpec::default();
    invalid.luminous_flux_lm = -5.;
    assert!(batch(invalid).lower(&editor).is_err());

    commit(&mut editor, &batch(LampSpec::default()), "lamp-original");
    let id = editor.project.elements[0].id;
    let wrong_type: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "edits": [{
            "operation": "update",
            "target": {"kind": "existing", "value": id},
            "geometry": {"type": "line", "start": {"x": 0., "y": 0.}, "end": {"x": 1., "y": 0.}}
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
    assert!(batch(LampSpec::default()).lower(&editor).is_err());
}

#[test]
fn lamp_format53_stacks_on_morph52_and_rejects_false_version_claims() {
    let mut editor = Editor::new(Project::default());
    let morph_batch: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [{
            "name": "m",
            "story": 0,
            "layer": 0,
            "material": "plaster",
            "geometry": {"type": "morph", "spec": openarchi_core::morph::MorphSpec::default()}
        }]
    }))
    .unwrap();
    commit(&mut editor, &morph_batch, "morph-first");
    let morph_only = JsonAdapter.export(&editor.project).unwrap();
    let mut value: Value = serde_json::from_slice(&morph_only).unwrap();
    assert_eq!(value["schema_version"], 52);
    value["schema_version"] = json!(53);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&value).unwrap())
            .is_err()
    );

    commit(&mut editor, &batch(LampSpec::default()), "lamp-stacked");
    let combined = JsonAdapter.export(&editor.project).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&combined).unwrap()["schema_version"],
        53
    );
    assert_eq!(JsonAdapter.import(&combined).unwrap(), editor.project);
}

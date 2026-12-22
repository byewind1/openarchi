use openarchi_core::{
    annotation::{
        AnnotationGeometry, AnnotationMeasurement, AnnotationMode, AnnotationSpec, DimensionAnchor,
        DimensionSource,
    },
    automation::ReadService,
    automation_registry::NativeBatch,
    command::ModelCommand,
    drafting::{DraftingGeometry, DraftingSpec},
    editor::Editor,
    model::{Material, Point, Project, Shape},
};
use serde_json::{Value, json};

fn annotation_spec(source: Option<[DimensionSource; 2]>) -> AnnotationSpec {
    AnnotationSpec {
        mode: if source.is_some() {
            AnnotationMode::Associative
        } else {
            AnnotationMode::Static
        },
        geometry: AnnotationGeometry::Linear {
            start: Point::new(0., 0.),
            end: Point::new(8., 0.),
            axis_degrees: 0.,
            offset_m: 1.,
            source,
        },
        text_height_m: 0.25,
        marker_size_m: 0.08,
        length_decimals: 3,
        angle_decimals: 2,
    }
}

/// Wall (0,0)-(8,0) with an associative linear dimension on its endpoints.
fn fixture() -> Editor {
    let mut p = Project::default();
    let wall = p.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(8., 0.),
            height: 3.,
            thickness: 0.2,
        },
    );
    p.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::Annotation {
                    spec: annotation_spec(Some([
                        DimensionSource {
                            element: wall,
                            anchor: DimensionAnchor::Start,
                        },
                        DimensionSource {
                            element: wall,
                            anchor: DimensionAnchor::End,
                        },
                    ])),
                },
                style: Default::default(),
                source_identity: None,
            },
        },
    );
    let editor = Editor::new(p);
    assert!(editor.geometry_report().first_error().is_none());
    editor
}

fn dimension_spec(editor: &Editor) -> AnnotationSpec {
    let element = editor
        .project
        .elements
        .iter()
        .find(|e| matches!(e.shape, Shape::Drafting { .. }))
        .unwrap();
    let Shape::Drafting { spec } = &element.shape else {
        panic!()
    };
    let DraftingGeometry::Annotation { spec } = &spec.geometry else {
        panic!()
    };
    spec.clone()
}

fn measurement(editor: &Editor) -> f64 {
    let spec = dimension_spec(editor);
    let view = openarchi_core::annotation::associative_view(&editor.project, &spec).unwrap();
    match view.derive().unwrap().measurement.unwrap() {
        AnnotationMeasurement::Metres(value) => value,
        other => panic!("unexpected measurement {other:?}"),
    }
}

#[test]
fn associative_dimension_tracks_wall_move_without_touching_the_annotation() {
    let mut e = fixture();
    let wall = e.project.elements[0].id;
    let dim = e.project.elements[1].id;
    assert!((measurement(&e) - 8.).abs() < 1e-9);
    let dimension_before = e.project.elements[1].clone();
    // Moving the host updates the derived value; the annotation element is
    // untouched (one wall move command, one undo entry).
    e.apply(ModelCommand::MoveElements {
        ids: vec![wall],
        offset: Point::new(2., 3.),
    })
    .unwrap();
    assert_eq!(e.project.elements[1], dimension_before);
    assert_eq!(e.undo.len(), 1);
    assert!(
        (measurement(&e) - 8.).abs() < 1e-9,
        "translation keeps length"
    );
    // Stretching the wall changes the value live (wall start sits at (2,3)
    // after the translation, so the end moves to (13,3) for a length of 11).
    let mut wall_element = e.project.elements[0].clone();
    if let Shape::Wall { end, .. } = &mut wall_element.shape {
        *end = Point::new(13., 3.);
    }
    e.apply(ModelCommand::UpdateElement {
        element: wall_element,
    })
    .unwrap();
    assert!((measurement(&e) - 11.).abs() < 1e-9);
    e.undo();
    assert!((measurement(&e) - 8.).abs() < 1e-9);
    e.redo();
    assert!((measurement(&e) - 11.).abs() < 1e-9);
    // The rendered snapshot shows the stretched value.
    let mut batch = e.geometry_batch(&[wall, dim], None).unwrap();
    let source = batch.source(dim).unwrap();
    let openarchi_core::derivation_cache::GeometrySource::Drafting(g) = source.source.as_ref()
    else {
        panic!("dimension derives as drafting");
    };
    assert!(
        g.geometry
            .text_runs
            .iter()
            .any(|run| run.text.contains("11.000"))
    );
}

#[test]
fn wall_split_keeps_the_anchor_on_the_original_segment() {
    // The first segment keeps the original id, so a Start/End pair follows
    // that segment; documented OpenArchi semantics for splits, not a claimed
    // Archicad equivalence (see the associative-dimensions contract).
    let mut e = fixture();
    let wall = e.project.elements[0].id;
    use openarchi_core::reshape::ReshapeCommand;
    e.reshape(ReshapeCommand::InsertWallNode {
        id: wall,
        point: Point::new(5., 0.),
        split: 0.625,
    })
    .unwrap();
    let first = e.project.elements.iter().find(|el| el.id == wall).unwrap();
    let (start, end) = openarchi_core::geometry::wall_reference_line(first).unwrap();
    assert!(
        (end.x - 5.).abs() < 1e-9,
        "original wall keeps the first segment"
    );
    let spec = dimension_spec(&e);
    let view = openarchi_core::annotation::associative_view(&e.project, &spec).unwrap();
    if let AnnotationGeometry::Linear {
        start: s, end: en, ..
    } = &view.geometry
    {
        assert!((s.x - start.x).abs() < 1e-9 && (s.y - start.y).abs() < 1e-9);
        assert!((en.x - end.x).abs() < 1e-9 && (en.y - end.y).abs() < 1e-9);
    } else {
        panic!("linear geometry expected");
    }
}

#[test]
fn deleting_the_host_explicitly_detaches_inside_one_command() {
    let mut e = fixture();
    let wall = e.project.elements[0].id;
    let dim = e.project.elements[1].id;
    let undo_len = e.undo.len();
    e.apply(ModelCommand::RemoveElements { ids: vec![wall] })
        .unwrap();
    assert_eq!(e.undo.len(), undo_len + 1, "one atomic command");
    let element = e
        .project
        .elements
        .iter()
        .find(|el| el.id == dim)
        .unwrap()
        .clone();
    let Shape::Drafting { spec } = &element.shape else {
        panic!()
    };
    let DraftingGeometry::Annotation { spec } = &spec.geometry else {
        panic!()
    };
    assert_eq!(
        spec.mode,
        AnnotationMode::Static,
        "explicit detach, never a dangling reference"
    );
    if let AnnotationGeometry::Linear {
        start, end, source, ..
    } = &spec.geometry
    {
        assert!(source.is_none());
        assert!((end.x - 8.).abs() < 1e-9, "last resolved endpoints frozen");
        assert!((start.x).abs() < 1e-9);
    } else {
        panic!()
    }
    e.undo();
    assert!(e.project.elements.iter().any(|el| el.id == wall));
    assert_eq!(dimension_spec(&e).mode, AnnotationMode::Associative);
    assert!((measurement(&e) - 8.).abs() < 1e-9);
}

#[test]
fn cli_create_validate_reject_and_persist() {
    let mut e = fixture();
    let wall = e.project.elements[0].id;
    let spec_json = |source: Value| {
        json!({"type":"dimension","spec":{"mode":"associative","geometry":{"kind":"linear",
            "start":{"x":0.,"y":0.},"end":{"x":8.,"y":0.},"axis_degrees":0.,"offset_m":1.,
            "source":source},
            "text_height_m":0.25,"marker_size_m":0.08,"length_decimals":3,"angle_decimals":2}})
    };
    let create = |geometry: Value, name: &str| {
        serde_json::from_value::<NativeBatch>(json!({
            "version":1,
            "creates":[{"name":name,"story":0,"layer":1,"material":"plaster","geometry":geometry}]
        }))
        .unwrap()
    };
    let valid = create(
        spec_json(json!([
            {"element": wall, "anchor": "start"},
            {"element": wall, "anchor": "end"}
        ])),
        "assoc-dim",
    );
    let prepared = e
        .prepare_batch_change(e.revision, &valid.lower(&e).unwrap())
        .unwrap();
    e.commit_change("assoc-create", &prepared).unwrap();
    let created = e.project.elements.last().unwrap().clone();
    let Shape::Drafting { spec } = &created.shape else {
        panic!()
    };
    let DraftingGeometry::Annotation { spec } = &spec.geometry else {
        panic!()
    };
    assert_eq!(spec.mode, AnnotationMode::Associative);
    // The value and persistence roundtrip agree.
    assert_eq!(
        openarchi_core::model::ModelAdapter::import(
            &openarchi_core::storage::JsonAdapter,
            &openarchi_core::model::ModelAdapter::export(
                &openarchi_core::storage::JsonAdapter,
                &e.project
            )
            .unwrap()
        )
        .unwrap()
        .elements
        .last()
        .unwrap(),
        &created
    );
    // Rejections: missing host, non-wall host, associative without source,
    // static with source.
    for invalid in [
        spec_json(json!([
            {"element": 999, "anchor": "start"},
            {"element": wall, "anchor": "end"}
        ])),
        json!({"type":"dimension","spec":{"mode":"associative","geometry":{"kind":"linear",
            "start":{"x":0.,"y":0.},"end":{"x":8.,"y":0.},"axis_degrees":0.,"offset_m":1.},
            "text_height_m":0.25,"marker_size_m":0.08,"length_decimals":3,"angle_decimals":2}}),
        json!({"type":"dimension","spec":{"mode":"static","geometry":{"kind":"linear",
            "start":{"x":0.,"y":0.},"end":{"x":8.,"y":0.},"axis_degrees":0.,"offset_m":1.,
            "source":[{"element":wall,"anchor":"start"},{"element":wall,"anchor":"end"}]},
            "text_height_m":0.25,"marker_size_m":0.08,"length_decimals":3,"angle_decimals":2}}),
    ] {
        let batch = create(invalid, "bad");
        assert!(batch.lower(&e).is_err(), "invalid source must reject");
    }
    // Readback returns the live resolved measurement.
    let service = ReadService::new("dim-read".into());
    let target = service.target(&e);
    let read = service
        .query(
            &e,
            &openarchi_core::automation::Query {
                design_scope: Default::default(),
                target,
                expected_revision: e.revision,
                ids: vec![created.id],
                kind: None,
                story: None,
                region: None,
                fields: vec!["annotation".into()],
                limit: 10,
                cursor: None,
            },
        )
        .unwrap();
    let measured = &read["elements"][0]["annotation"]["measurement"];
    assert_eq!(measured["unit"], "metres");
    let value = measured["value"].as_f64().unwrap();
    assert!((value - 8.).abs() < 1e-6, "readback shows the live value");
}

#[test]
fn schema_and_kinds_stay_consistent() {
    let d = openarchi_core::automation_registry::describe("dimension").unwrap();
    let text = d["unsupported"].as_str().unwrap();
    assert!(text.contains("associative linear source"));
    assert!(text.contains("deleting the host explicitly detaches"));
    assert!(text.contains("no node anchors on polygonal outlines"));
}

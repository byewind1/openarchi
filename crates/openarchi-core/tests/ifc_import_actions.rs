//! Core tests for align-to-anchor, Proxy->Zone and skeleton locking.

use openarchi_core::cad_reference::Transform;
use openarchi_core::editor::Editor;
use openarchi_core::ifc_import::{
    apply_transform_to_elements, convert_proxy_to_zone, is_imported_proxy, lock_imported_skeleton,
};
use openarchi_core::model::{Material, Point, Project, Shape};
use openarchi_core::morph::MorphSpec;

fn tetra_project() -> (Project, u64) {
    let mut project = Project::default();
    let id = project.add(
        0,
        Material::Concrete,
        Shape::Morph {
            spec: MorphSpec::default(),
        },
    );
    let element = project.elements.iter_mut().find(|e| e.id == id).unwrap();
    element.name = "space_ref".into();
    element.semantic_key = Some("G-SPACE".into());
    element.scope = Some("ifc_space_reference".into());
    (project, id)
}

#[test]
fn two_point_transform_maps_anchor_scale_angle_and_elevation() {
    let t = Transform::from_two_points(
        [0.0, 0.0],
        [10.0, 0.0],
        Point::new(100.0, 200.0),
        Point::new(100.0, 210.0),
        2.5,
    )
    .unwrap();
    let mapped = t.world([10.0, 0.0]);
    assert!((mapped.x - 100.0).abs() < 1e-6);
    assert!((mapped.y - 210.0).abs() < 1e-6);
    assert!((t.metres_per_unit - 1.0).abs() < 1e-9);
    assert!((t.angle - 90.0).abs() < 1e-6);
    assert_eq!(t.elevation, 2.5);
    assert!(
        Transform::from_two_points(
            [0., 0.],
            [0., 0.],
            Point::new(0., 0.),
            Point::new(1., 0.),
            0.
        )
        .is_err()
    );
}

#[test]
fn align_is_one_undoable_transaction_and_proxy_converts_to_zone() {
    let (project, id) = tetra_project();
    assert!(is_imported_proxy(&project.elements[0]));
    let mut editor = Editor::new(project);
    let before = editor.project.clone();
    let transform = Transform::from_two_points(
        [0., 0.],
        [2., 0.],
        Point::new(10., 20.),
        Point::new(12., 20.),
        1.0,
    )
    .unwrap();
    let mut next = editor.project.clone();
    assert_eq!(
        apply_transform_to_elements(&mut next, &[id], &transform).unwrap(),
        1
    );
    let moved = next.elements[0].clone();
    let Shape::Morph { spec } = &moved.shape else {
        panic!("expected morph");
    };
    assert!((spec.vertices[0][0] - 10.0).abs() < 1e-6);
    assert!((spec.vertices[0][1] - 20.0).abs() < 1e-6);
    assert!((spec.vertices[0][2] - 1.0).abs() < 1e-6);
    editor.apply_atomic_project(next).unwrap();
    assert_eq!(editor.undo.len(), 1);
    editor.undo();
    assert_eq!(editor.project, before);

    let mut next = editor.project.clone();
    let zone_id = convert_proxy_to_zone(&mut next, id).unwrap();
    assert_eq!(zone_id, id);
    assert!(matches!(next.elements[0].shape, Shape::Zone { .. }));
    assert_eq!(next.elements[0].scope.as_deref(), Some("ifc_import:zone"));
    let Shape::Zone { spec } = &next.elements[0].shape else {
        panic!("expected zone");
    };
    assert!(spec.validate().is_ok());
    assert!(spec.area() > 0.4);
    editor.apply_atomic_project(next).unwrap();
    assert_eq!(editor.undo.len(), 1);
    let mut next = editor.project.clone();
    assert_eq!(lock_imported_skeleton(&mut next, &[id]).unwrap(), 1);
    assert!(next.elements[0].manual_lock);
}

use openarchi_core::model::{Element, Material, Point, Project, Shape};
use openarchi_core::slab_geometry;

fn slab(corner_radius: f64, top_chamfer: f64) -> Element {
    let mut project = Project::default();
    let id = project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(4., 3.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius,
            top_chamfer,
        },
    );
    let element = project.elements.iter_mut().find(|e| e.id == id).unwrap();
    element.name = "Rounded slab".into();
    element.clone()
}

#[test]
fn slab_corner_radius_and_top_chamfer_derive_closed_geometry() {
    let element = slab(0.4, 0.05);
    let derived = slab_geometry::derive(&element, 0.).unwrap();
    assert_eq!(derived.top_contour.arcs.iter().flatten().count(), 4);
    assert!((derived.plan_area_m2 - (12.0 - (4.0 - std::f64::consts::PI) * 0.16)).abs() < 1e-6);
    assert_eq!(derived.bounds[0].z, -0.2);
    assert_eq!(derived.bounds[1].z, 0.0);
    assert!(derived.volume_m3 > 0.);
    assert!(derived.volume_m3 < derived.plan_area_m2 * 0.2);
    // Values serialize only when non-default and round-trip exactly.
    let value = serde_json::to_value(&element).unwrap();
    assert_eq!(value["shape"]["corner_radius"], 0.4);
    assert_eq!(value["shape"]["top_chamfer"], 0.05);
    let plain = slab(0., 0.);
    let plain_value = serde_json::to_value(&plain).unwrap();
    assert!(plain_value["shape"].get("corner_radius").is_none());
    assert!(plain_value["shape"].get("top_chamfer").is_none());
    let round: Element = serde_json::from_value(value).unwrap();
    assert_eq!(round, element);
}

#[test]
fn slab_corner_radius_and_top_chamfer_reject_specific_violations() {
    let element = slab(3.0, 0.);
    let err = slab_geometry::derive(&element, 0.).unwrap_err();
    assert_eq!(err.code, "INVALID_SLAB_CORNER_RADIUS");
    assert!(
        err.message.contains("corner_radius=3.000"),
        "{}",
        err.message
    );
    assert!(err.message.contains("maximum"), "{}", err.message);

    let element = slab(0.4, 0.3);
    let err = slab_geometry::derive(&element, 0.).unwrap_err();
    assert_eq!(err.code, "INVALID_SLAB_CHAMFER");
    assert!(err.message.contains("top_chamfer=0.300"), "{}", err.message);
    assert!(err.message.contains("thickness 0.200"), "{}", err.message);

    let element = slab(-1.0, 0.);
    let err = slab_geometry::derive(&element, 0.).unwrap_err();
    assert_eq!(err.code, "INVALID_SLAB_CORNER_RADIUS");

    let mut project = Project::default();
    let id = project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(4., 3.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 3.0,
            top_chamfer: 0.0,
        },
    );
    project
        .elements
        .iter_mut()
        .find(|e| e.id == id)
        .unwrap()
        .name = "Bad slab".into();
    let message = project.validate().unwrap_err();
    assert!(message.contains("corner_radius"), "{message}");
}

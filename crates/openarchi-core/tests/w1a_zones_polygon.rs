use openarchi_core::{
    model::Point,
    zones::{ZoneSpec, surfaces::ZoneSurface},
};

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}
fn square() -> ZoneSpec {
    ZoneSpec {
        surface: ZoneSurface::default(),
        purpose: "office".into(),
        outline: vec![p(0., 0.), p(4., 0.), p(4., 3.), p(0., 3.)],
        holes: vec![],
        height: 3.,
        bottom_offset: 0.,
        label_position: None,
    }
}

#[test]
fn zone_insert_vertex_keeps_area_and_adds_a_node() {
    let mut zone = square();
    zone.insert_vertex(0, p(2., 0.)).unwrap();
    assert_eq!(zone.outline.len(), 5);
    assert_eq!(zone.outline[1], p(2., 0.));
    assert!((zone.area() - 12.).abs() < 1e-9);
    zone.validate().unwrap();
}

#[test]
fn zone_move_and_remove_vertex_reuse_the_kernel_collapse() {
    let mut zone = square();
    zone.move_vertex(1, p(5., 0.)).unwrap();
    assert!((zone.area() - 13.5).abs() < 1e-9, "area {}", zone.area());
    zone.validate().unwrap();

    let mut zone = square();
    zone.remove_vertex(1).unwrap();
    assert_eq!(zone.outline.len(), 3);
    assert!((zone.area() - 6.).abs() < 1e-9, "area {}", zone.area());
    zone.validate().unwrap();
    let before = zone.clone();
    assert!(zone.remove_vertex(0).is_err());
    assert_eq!(zone, before);

    let mut zone = square();
    zone.move_vertex(3, p(0., 0.)).unwrap();
    assert_eq!(
        zone.outline.len(),
        3,
        "moving onto a neighbour collapses it"
    );
}

#[test]
fn zone_offsets_reuse_the_kernel_normal_and_ring_rules() {
    let mut edge = square();
    edge.offset_edge(0, p(2., 0.), p(2., 0.5)).unwrap();
    assert!((edge.area() - 10.).abs() < 1e-9, "area {}", edge.area());
    assert!((edge.outline[0].y - 0.5).abs() < 1e-9);
    assert!((edge.outline[1].y - 0.5).abs() < 1e-9);
    edge.validate().unwrap();

    let mut ring = square();
    ring.offset_outline(p(2., 0.), p(2., 0.5)).unwrap();
    assert!((ring.area() - 6.).abs() < 1e-9, "area {}", ring.area());
    ring.validate().unwrap();
}

#[test]
fn zone_union_and_subtract_reuse_the_kernel_boolean() {
    let mut union = square();
    union
        .union_polygon(&[p(2., 0.), p(6., 0.), p(6., 2.), p(2., 2.)])
        .unwrap();
    assert!((union.area() - 16.).abs() < 1e-9, "area {}", union.area());
    assert_eq!(union.outline.len(), 6);
    union.validate().unwrap();

    let mut subtract = square();
    subtract
        .subtract_polygon(&[p(1., 1.), p(3., 1.), p(3., 2.), p(1., 2.)])
        .unwrap();
    assert_eq!(subtract.holes.len(), 1);
    assert!(
        (subtract.area() - 10.).abs() < 1e-9,
        "area {}",
        subtract.area()
    );
    subtract.validate().unwrap();

    // A subtraction that splits the space is rejected instead of dropping a part.
    let mut split = square();
    let before = split.clone();
    let err = split
        .subtract_polygon(&[p(1.5, -1.), p(2.5, -1.), p(2.5, 4.), p(1.5, 4.)])
        .unwrap_err();
    assert!(err.contains("disjoint"), "error {err}");
    assert_eq!(split, before);
}

#[test]
fn zone_kernel_rejects_invalid_input_without_mutating_the_spec() {
    let mut zone = square();
    let before = zone.clone();
    assert!(zone.insert_vertex(9, p(1., 1.)).is_err());
    assert_eq!(zone, before);
    assert!(zone.insert_vertex(0, p(f64::NAN, 0.)).is_err());
    assert_eq!(zone, before);
    assert!(zone.offset_edge(0, p(2., 0.), p(2., 0.)).is_err());
    assert_eq!(zone, before);
    assert!(
        zone.union_polygon(&[p(10., 10.), p(11., 10.), p(11., 11.)])
            .is_err()
    );
    assert_eq!(zone, before);
}

use glam::DVec3;
use openarchi_core::{
    cutaway::CuttingPlane,
    cutaway_display::{CutawayDisplayGeometry, collect_geometry, readback},
    editor::Editor,
    model::{Material, Point, Project, Shape},
};

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-8, "{a} != {b}");
}
fn sides(frame: &[DVec3; 4]) -> [f64; 2] {
    let mut lengths = [frame[0].distance(frame[1]), frame[1].distance(frame[2])];
    lengths.sort_by(f64::total_cmp);
    lengths
}
fn cloud() -> Vec<DVec3> {
    let n = DVec3::new(1., 1., 0.).normalize();
    let across = DVec3::new(1., -1., 0.).normalize();
    let origin = DVec3::new(54653., 43121., 8.);
    (0..8)
        .map(|i| {
            origin
                + n * (if i & 1 == 0 { -50. } else { 50. })
                + across * (if i & 2 == 0 { -1. } else { 1. })
                + DVec3::Z * (if i & 4 == 0 { 0. } else { 4. })
        })
        .collect()
}
#[test]
fn oblique_frame_uses_actual_silhouette_not_world_box_or_diagonal_square() {
    let points = cloud();
    let geometry = CutawayDisplayGeometry::from_points(points.clone());
    let n = DVec3::new(1., 1., 0.).normalize();
    let plane = CuttingPlane::new(1, n.to_array(), n.dot(points[0])).unwrap();
    let rectangle = geometry.rectangle(&plane);
    near(sides(&rectangle)[0], 2.12);
    near(sides(&rectangle)[1], 4.24);
    let u = (rectangle[1] - rectangle[0]).normalize();
    let v = (rectangle[3] - rectangle[0]).normalize();
    near(u.dot(v), 0.);
    for p in points {
        let relative = p - rectangle[0];
        assert!((-1e-8..=rectangle[0].distance(rectangle[1]) + 1e-8).contains(&relative.dot(u)));
        assert!((-1e-8..=rectangle[0].distance(rectangle[3]) + 1e-8).contains(&relative.dot(v)));
    }
    for p in rectangle {
        near(n.dot(p), plane.offset_m);
    }
}
#[test]
fn offset_reverse_and_direction_updates_keep_correct_footprint() {
    let geometry = CutawayDisplayGeometry::from_points(cloud());
    let n = DVec3::new(1., 1., 0.).normalize();
    let first = geometry.rectangle(&CuttingPlane::new(1, n.to_array(), 10.).unwrap());
    let moved = geometry.rectangle(&CuttingPlane::new(1, n.to_array(), 210.).unwrap());
    for (a, b) in first.into_iter().zip(moved) {
        assert!((b - a - n * 200.).length() < 1e-8);
    }
    let reversed = geometry.rectangle(&CuttingPlane::new(1, (-n).to_array(), -10.).unwrap());
    for a in first {
        assert!(reversed.iter().any(|b| a.distance(*b) < 1e-8));
    }
    let turned = geometry.rectangle(&CuttingPlane::new(1, [0., 0., 1.], 10.).unwrap());
    near(sides(&turned)[0], 2.12);
    near(sides(&turned)[1], 106.);
}
#[test]
fn empty_flat_and_degenerate_geometry_have_finite_pickable_rectangles() {
    for points in [
        vec![],
        vec![DVec3::splat(80.)],
        vec![DVec3::ZERO, DVec3::new(100., 0., 0.)],
    ] {
        let geometry = CutawayDisplayGeometry::from_points(points);
        let frame = geometry.rectangle(&CuttingPlane::new(1, [0., 0., 1.], 0.).unwrap());
        assert!(frame.iter().all(|p| p.is_finite()));
        assert!(frame[0].distance(frame[1]) >= 0.099999);
        assert!(frame[1].distance(frame[2]) >= 0.099999);
    }
}
fn editor() -> Editor {
    let mut p = Project::default();
    p.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(100., 4.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    p.add(
        0,
        Material::Concrete,
        Shape::Polyline {
            points: vec![Point::new(-80000., -80000.), Point::new(80000., 80000.)],
            arcs: vec![],
        },
    );
    p.plan_options.cutaway.enabled = true;
    p.plan_options.cutaway.planes = vec![CuttingPlane::new(1, [0., 0., 1.], -100.).unwrap()];
    p.plan_options.cutaway.next_id = 2;
    Editor::new(p)
}
#[test]
fn source_geometry_ignores_2d_extent_and_does_not_shrink_after_cut_or_hide() {
    let mut e = editor();
    let before = e.project.clone();
    let revision = e.revision;
    let geometry = e.with_geometry_read(collect_geometry).unwrap();
    let frame = geometry.rectangle(&e.project.plan_options.cutaway.planes[0]);
    near(sides(&frame)[0], 4.24);
    near(sides(&frame)[1], 106.);
    let out = readback(&e);
    assert_eq!(
        out["rectangles"][0]["corners_m"],
        serde_json::json!(frame.map(|p| p.to_array()))
    );
    assert_eq!(e.project, before);
    assert_eq!(e.revision, revision);
    e.project.plan_options.cutaway.enabled = false;
    e.project.plan_options.cutaway.show_planes = false;
    assert_eq!(out["rectangles"], readback(&e)["rectangles"]);
}
#[test]
fn model_extent_change_is_reflected_by_shared_readback() {
    let mut e = editor();
    let before = readback(&e);
    let mut element = e.project.elements[0].clone();
    if let Shape::Slab { max, .. } = &mut element.shape {
        max.x = 200.;
    }
    e.apply(openarchi_core::command::ModelCommand::UpdateElement { element })
        .unwrap();
    let after = readback(&e);
    assert_ne!(before["rectangles"], after["rectangles"]);
    let points: Vec<[f64; 3]> =
        serde_json::from_value(after["rectangles"][0]["corners_m"].clone()).unwrap();
    let frame: [DVec3; 4] = points
        .into_iter()
        .map(DVec3::from_array)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    near(sides(&frame)[1], 212.);
}

#[test]
fn terrain_geometry_participates_in_the_complete_model_envelope() {
    use openarchi_core::site::terrain::{Geometry, Origin, Placement, Terrain};
    let mut e = editor();
    let geometry = Geometry {
        vertices: vec![[0., 0., 0.], [300., 0., 0.], [300., 10., 0.], [0., 10., 0.]],
        faces: vec![[0, 1, 2], [0, 2, 3]],
    };
    e.project.site.terrain = Some(Terrain {
        name: "Test site".into(),
        origin: Origin {
            source_sha256: "a".repeat(64),
            unit: openarchi_core::project_repository::LengthUnit::Metre,
            placement: Placement::ModelXyz,
        },
        imported: geometry.clone(),
        geometry,
    });
    let geometry = e.with_geometry_read(collect_geometry).unwrap();
    let rectangle = geometry.rectangle(&e.project.plan_options.cutaway.planes[0]);
    near(sides(&rectangle)[0], 10.6);
    near(sides(&rectangle)[1], 318.);
    assert!(geometry.skipped_element_ids.is_empty());
}

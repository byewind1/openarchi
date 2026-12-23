//! Regression matrix for analytic straight ↔ arc wall joins.
//!
//! Every case derives the real wall solid and asserts the shared 2D/3D outline
//! is finite, non-degenerate and valid (a self-intersecting outline is rejected
//! by `wall_solid::derive` itself), and that the 3D mesh bounds agree with the
//! 2D plan outline.
use openarchi_core::model::{Material, Point, Project, Shape, WallContour};
use openarchi_core::wall_solid;

fn add_wall(project: &mut Project, start: Point, end: Point, thickness: f64) -> u64 {
    project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start,
            end,
            thickness,
            height: 3.,
        },
    )
}

fn add_arc(project: &mut Project, start: Point, end: Point, through: Point, thickness: f64) -> u64 {
    let id = add_wall(project, start, end, thickness);
    let arc = openarchi_core::geometry::arc_segment_through(start, end, through).expect("arc");
    project
        .elements
        .iter_mut()
        .find(|element| element.id == id)
        .unwrap()
        .wall_contour = Some(WallContour::Arc { arc });
    id
}

fn set_reference_offset(project: &mut Project, id: u64, offset: f64) {
    let element = project
        .elements
        .iter_mut()
        .find(|element| element.id == id)
        .unwrap();
    let mut settings = element.wall_settings.clone().unwrap_or_default();
    settings.geometry.reference_offset = offset;
    element.wall_settings = Some(settings);
}

fn bounds(points: &[Point]) -> (f64, f64, f64, f64) {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in points {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    (min_x, max_x, min_y, max_y)
}

fn derive_and_check(project: &Project, id: u64) {
    let wall = project
        .elements
        .iter()
        .find(|element| element.id == id)
        .expect("wall");
    let derived = wall_solid::derive(project, wall).expect("wall derives to a valid solid");
    let geometry = &derived.geometry;
    assert!(geometry.plan_path.len() >= 3, "outline too short");
    assert!(
        geometry
            .plan_path
            .iter()
            .all(|p| p.x.is_finite() && p.y.is_finite()),
        "NaN in outline"
    );
    assert!(
        geometry
            .plan_path
            .windows(2)
            .all(|w| w[0].distance(w[1]) > 1e-9),
        "degenerate outline edge"
    );
    assert!(!geometry.mesh.triangles.is_empty(), "no 3D triangles");
    assert!(geometry.material_volume_m3 > 0., "zero material volume");
    // 2D / 3D consistency: the mesh bounds match the plan outline bounds.
    if let Some([min, max]) = geometry.bounds {
        let (px0, px1, py0, py1) = bounds(&geometry.plan_path);
        assert!((min.x - px0).abs() < 0.25, "mesh min.x vs plan min.x");
        assert!((max.x - px1).abs() < 0.25, "mesh max.x vs plan max.x");
        assert!((min.y - py0).abs() < 0.25, "mesh min.y vs plan min.y");
        assert!((max.y - py1).abs() < 0.25, "mesh max.y vs plan max.y");
    }
}

#[test]
fn straight_arc_90_l_join_equal_thickness() {
    let mut project = Project::default();
    let straight = add_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.2);
    let arc = add_arc(
        &mut project,
        Point::new(4., 0.),
        Point::new(4., 4.),
        Point::new(6., 2.),
        0.2,
    );
    derive_and_check(&project, straight);
    derive_and_check(&project, arc);
}

#[test]
fn straight_arc_90_l_join_unequal_thickness() {
    let mut project = Project::default();
    let straight = add_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.3);
    let arc = add_arc(
        &mut project,
        Point::new(4., 0.),
        Point::new(4., 4.),
        Point::new(6., 2.),
        0.15,
    );
    derive_and_check(&project, straight);
    derive_and_check(&project, arc);
}

#[test]
fn straight_arc_acute_and_obtuse_l_joins() {
    for through in [Point::new(7., 1.5), Point::new(3., 3.)] {
        let mut project = Project::default();
        let straight = add_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.2);
        let arc = add_arc(
            &mut project,
            Point::new(4., 0.),
            Point::new(4., 4.),
            through,
            0.2,
        );
        derive_and_check(&project, straight);
        derive_and_check(&project, arc);
    }
}

#[test]
fn straight_arc_near_tangent_and_tangent() {
    for through in [Point::new(6., 0.01), Point::new(6., 0.5)] {
        let mut project = Project::default();
        let straight = add_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.2);
        let arc = add_arc(
            &mut project,
            Point::new(4., 0.),
            Point::new(8., 0.2),
            through,
            0.2,
        );
        derive_and_check(&project, straight);
        derive_and_check(&project, arc);
    }
}

#[test]
fn direction_flip_and_reference_offset() {
    for reverse in [false, true] {
        for offset in [-0.06, 0.0, 0.06] {
            let mut project = Project::default();
            let (start, end) = if reverse {
                (Point::new(4., 0.), Point::new(0., 0.))
            } else {
                (Point::new(0., 0.), Point::new(4., 0.))
            };
            let straight = add_wall(&mut project, start, end, 0.2);
            if offset != 0.0 {
                set_reference_offset(&mut project, straight, offset);
            }
            let arc = add_arc(
                &mut project,
                Point::new(4., 0.),
                Point::new(4., 4.),
                Point::new(6., 2.),
                0.2,
            );
            derive_and_check(&project, straight);
            derive_and_check(&project, arc);
        }
    }
}

#[test]
fn t_join_straight_into_arc_convex_and_concave() {
    // Host arc: right half of a circle centred at (4,2), radius 2.
    for (branch_start, branch_end) in [
        (Point::new(8., 2.), Point::new(6.1, 2.)), // convex (outer face) side
        (Point::new(2., 2.), Point::new(5.9, 2.)), // concave (inner face) side
    ] {
        let mut project = Project::default();
        let arc = add_arc(
            &mut project,
            Point::new(4., 0.),
            Point::new(4., 4.),
            Point::new(6., 2.),
            0.2,
        );
        let branch = add_wall(&mut project, branch_start, branch_end, 0.2);
        derive_and_check(&project, arc);
        derive_and_check(&project, branch);
    }
}

#[test]
fn t_join_arc_into_straight() {
    let mut project = Project::default();
    let host = add_wall(&mut project, Point::new(0., 2.), Point::new(12., 2.), 0.25);
    // Arc branch ends on the host's face at (6,2.125).
    let branch = add_arc(
        &mut project,
        Point::new(6., 6.),
        Point::new(6., 2.125),
        Point::new(8., 4.),
        0.2,
    );
    derive_and_check(&project, host);
    derive_and_check(&project, branch);
}

#[test]
fn tiny_inner_radius_does_not_panic() {
    let mut project = Project::default();
    let straight = add_wall(&mut project, Point::new(0., 0.), Point::new(1., 0.), 0.2);
    // Radius 0.12 with half-thickness 0.1 leaves an inner radius of 0.02.
    let arc = add_arc(
        &mut project,
        Point::new(1., 0.),
        Point::new(1., 0.24),
        Point::new(1.12, 0.12),
        0.2,
    );
    derive_and_check(&project, straight);
    derive_and_check(&project, arc);
}

#[test]
fn straight_straight_join_regression() {
    let mut project = Project::default();
    let a = add_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.2);
    let b = add_wall(&mut project, Point::new(4., 0.), Point::new(4., 4.), 0.2);
    derive_and_check(&project, a);
    derive_and_check(&project, b);
}

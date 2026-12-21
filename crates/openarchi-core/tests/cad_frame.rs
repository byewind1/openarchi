use openarchi_core::{
    cad_frame::CadFrame,
    cad_reference::Transform,
    model::{ArcSegment, Point},
    polyline_geometry::CurveSegment,
    slab_geometry::SlabChange,
};
fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}
fn close(a: Point, b: Point) {
    assert!(a.distance(b) < 1e-8, "{a:?} != {b:?}");
}
#[test]
fn rectangle_clips_crossing_lines_and_preserves_blank_frame_area() {
    let frame = CadFrame::rectangle([-2., -1., 3., 4.]);
    let g = frame.geometry().unwrap();
    assert_eq!(g.bounds, [-2., -1., 3., 4.]);
    assert!(g.contains(p(0., 0.), 0.));
    assert!(g.contains(p(3., 2.), 0.));
    assert!(!g.contains(p(3.1, 2.), 0.));
    let clipped = g.clip_segment(p(-10., 2.), p(10., 2.));
    assert_eq!(clipped.len(), 1);
    close(clipped[0][0], p(-2., 2.));
    close(clipped[0][1], p(3., 2.));
    assert!(g.clip_segment(p(-10., 5.), p(10., 5.)).is_empty());
}
#[test]
fn concave_frame_produces_multiple_visible_intervals() {
    let f = CadFrame {
        points: vec![
            p(0., 0.),
            p(5., 0.),
            p(5., 5.),
            p(4., 5.),
            p(4., 1.),
            p(1., 1.),
            p(1., 5.),
            p(0., 5.),
            p(0., 0.),
        ],
        arcs: vec![],
    };
    let g = f.geometry().unwrap();
    let parts = g.clip_segment(p(-1., 3.), p(6., 3.));
    assert_eq!(parts.len(), 2);
    close(parts[0][0], p(0., 3.));
    close(parts[0][1], p(1., 3.));
    close(parts[1][0], p(4., 3.));
    close(parts[1][1], p(5., 3.));
}
fn circle() -> CadFrame {
    let arc = Some(ArcSegment {
        radius: 2.,
        clockwise: false,
        large_arc: false,
    });
    CadFrame {
        points: vec![p(-2., 0.), p(2., 0.), p(-2., 0.)],
        arcs: vec![arc, arc],
    }
}
#[test]
fn curved_frame_contains_and_clips_analytic_arcs_without_persisting_samples() {
    let f = circle();
    let before = f.clone();
    let g = f.geometry().unwrap();
    assert!(g.contains(p(0., 0.), 0.));
    assert!(!g.contains(p(1.5, 1.5), 0.));
    assert!(g.contains(p(0., 2.), 0.));
    let pieces = g.clip_edge(p(-3., 0.), p(3., 0.), None).unwrap();
    assert_eq!(pieces.len(), 1);
    close(pieces[0].start, p(-2., 0.));
    close(pieces[0].end, p(2., 0.));
    let rectangle = CadFrame::rectangle([0., -3., 3., 3.]).geometry().unwrap();
    let arc = ArcSegment {
        radius: 2.,
        clockwise: false,
        large_arc: false,
    };
    let clipped = rectangle
        .clip_edge(p(-2., 0.), p(2., 0.), Some(arc))
        .unwrap();
    assert_eq!(clipped.len(), 1);
    assert_eq!(clipped[0].arc, Some(arc));
    close(clipped[0].start, p(0., -2.));
    close(clipped[0].end, p(2., 0.));
    assert_eq!(f, before);
    assert!(g.display_path_with_error(0.0001).len() > g.display_path_with_error(0.1).len());
}
#[test]
fn analytic_bounds_after_rotation_include_true_circle_extrema() {
    let g = circle().geometry().unwrap();
    let t = Transform {
        angle: 37.,
        xy: p(7., 11.),
        metres_per_unit: 2.,
        ..Default::default()
    };
    let points = g.world_extrema(&t);
    let bounds = points.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
    );
    for (a, b) in bounds.into_iter().zip([3., 7., 11., 15.]) {
        assert!((a - b).abs() < 1e-10);
    }
}
#[test]
fn shared_offset_edge_changes_only_frame_edge_and_exact_curve_edit_remains_curved() {
    let f = CadFrame::rectangle([0., 0., 1000., 1000.]);
    let changed = f
        .edited(1, &SlabChange::OffsetEdge, p(1000., 500.), p(1050., 500.))
        .unwrap();
    assert_eq!(
        changed.points,
        vec![
            p(0., 0.),
            p(1050., 0.),
            p(1050., 1000.),
            p(0., 1000.),
            p(0., 0.)
        ]
    );
    let curved = f
        .edited(1, &SlabChange::Curve, p(1000., 500.), p(1200., 500.))
        .unwrap();
    assert!(curved.arcs[1].is_some());
    assert!(matches!(
        curved.geometry().unwrap().segments[1],
        CurveSegment::Arc { .. }
    ));
}
#[test]
fn malformed_self_crossing_and_overlapping_frames_are_rejected() {
    for points in [
        vec![p(0., 0.), p(2., 2.), p(0., 2.), p(2., 0.), p(0., 0.)],
        vec![p(0., 0.), p(2., 0.), p(1., 0.), p(2., 2.), p(0., 0.)],
        vec![p(0., 0.), p(2., 0.), p(1., 2.)],
    ] {
        assert!(
            CadFrame {
                points,
                arcs: vec![]
            }
            .validate()
            .is_err()
        );
    }
    let mut f = circle();
    f.arcs[1].as_mut().unwrap().clockwise = true;
    assert!(f.validate().is_err());
}
#[test]
fn native_submicron_units_and_georeferenced_origin_do_not_use_construction_minimum() {
    let tiny = CadFrame::rectangle([0., 0., 1e-8, 1e-8]);
    let g = tiny.geometry().unwrap();
    assert!(g.contains(p(5e-9, 5e-9), 0.));
    let pieces = g.clip_segment(p(-1e-8, 5e-9), p(2e-8, 5e-9));
    assert_eq!(pieces.len(), 1);
    assert!((pieces[0][1].x - 1e-8).abs() < 1e-20);
    let large = CadFrame::rectangle([1e9, 2e9, 1e9 + 100., 2e9 + 200.]);
    assert!(
        large
            .geometry()
            .unwrap()
            .contains(p(1e9 + 50., 2e9 + 100.), 0.)
    );
}
#[test]
fn unsupported_boolean_results_are_explicit_and_original_is_unchanged() {
    let f = CadFrame::rectangle([0., 0., 10., 10.]);
    let original = f.clone();
    let result = f.edited(
        0,
        &SlabChange::SubtractPolygon(vec![p(2., 2.), p(8., 2.), p(8., 8.), p(2., 8.)]),
        p(0., 0.),
        p(1., 1.),
    );
    assert!(result.is_err());
    assert_eq!(f, original);
    assert!(
        circle()
            .edited(
                0,
                &SlabChange::AddPolygon(vec![p(0., 0.), p(3., 0.), p(3., 3.)]),
                p(0., 0.),
                p(1., 1.)
            )
            .is_err()
    );
}

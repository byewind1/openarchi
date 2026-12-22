//! S1 acceptance: exact closed cut fills, exact hidden-line removal, and honest
//! degradation for derived Section / Elevation / 3D Document projections.

use openarchi_core::{
    gsm::{
        self,
        instance::{Bundle, Instance},
    },
    model::{Material, OpeningKind, Point, Project, Shape},
    morph::MorphSpec,
    storage,
    viewpoint_projections::{
        Document3dSpec, Document3dViewpoint, ElevationSpec, ElevationViewpoint, LookSide,
        MAX_PROJECTED_EDGES, ProjectedEdge2D, ProjectedEdgeRole, SectionSpec, SectionViewpoint,
        derive_document_3d, derive_elevation, derive_section,
    },
};
use std::sync::Arc;
use std::time::Instant;

/// Closed, consistently outward-oriented box morph: 8 vertices, 12 faces.
fn box_spec(min: [f64; 3], max: [f64; 3]) -> MorphSpec {
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    MorphSpec {
        vertices: vec![
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ],
        faces: vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ],
    }
}

/// Square prism whose base is rotated 30 degrees: no edge is parallel to a
/// section baseline along X, so no projected edge collapses to a point and no
/// two edges of one prism share a projection.
fn tilted_prism_spec(cx: f64, cy: f64, r: f64, h: f64) -> MorphSpec {
    let base: [[f64; 2]; 4] = [30., 120., 210., 300.].map(|deg: f64| {
        let t = deg.to_radians();
        [cx + r * t.cos(), cy + r * t.sin()]
    });
    let mut vertices: Vec<[f64; 3]> = base.map(|[x, y]| [x, y, 0.]).to_vec();
    vertices.extend(base.map(|[x, y]| [x, y, h]));
    MorphSpec {
        vertices,
        faces: vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ],
    }
}

fn section_vp(
    id: u64,
    start: (f64, f64),
    end: (f64, f64),
    depth_m: f64,
    z_min: f64,
    z_max: f64,
) -> SectionViewpoint {
    SectionViewpoint {
        id,
        name: format!("SEC-{id}"),
        spec: SectionSpec {
            start: Point::new(start.0, start.1),
            end: Point::new(end.0, end.1),
            look_side: LookSide::Left,
            depth_m,
            z_min_m: z_min,
            z_max_m: z_max,
            scale: 100.,
        },
    }
}

fn elevation_vp(
    id: u64,
    start: (f64, f64),
    end: (f64, f64),
    depth_m: f64,
    z_min: f64,
    z_max: f64,
) -> ElevationViewpoint {
    ElevationViewpoint {
        id,
        name: format!("ELE-{id}"),
        spec: ElevationSpec {
            start: Point::new(start.0, start.1),
            end: Point::new(end.0, end.1),
            look_side: LookSide::Left,
            depth_m,
            z_min_m: z_min,
            z_max_m: z_max,
            scale: 100.,
        },
    }
}

fn doc3d_vp(id: u64, origin: [f64; 3], direction: [f64; 3], span: f64) -> Document3dViewpoint {
    Document3dViewpoint {
        id,
        name: format!("3DD-{id}"),
        spec: Document3dSpec {
            origin_m: origin,
            view_direction: direction,
            up: [0., 0., 1.],
            vertical_span_m: span,
            crop_m: None,
            scale: 100.,
        },
    }
}

fn polygon_area(ring: &[[f64; 2]]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.;
    }
    let mut double_area = 0.;
    for i in 0..n {
        let j = (i + 1) % n;
        double_area += ring[i][0] * ring[j][1] - ring[j][0] * ring[i][1];
    }
    (double_area * 0.5).abs()
}

/// Merged visible z-intervals of the projected edges that are vertical at
/// drawing coordinate `u`.
fn vertical_spans(edges: &[ProjectedEdge2D], u: f64) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = edges
        .iter()
        .filter(|e| {
            (e.start[0] - u).abs() < 1e-6
                && (e.end[0] - u).abs() < 1e-6
                && (e.start[1] - e.end[1]).abs() > 1e-9
        })
        .map(|e| {
            let (a, b) = (e.start[1], e.end[1]);
            if a <= b { (a, b) } else { (b, a) }
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    merge_spans(spans)
}

/// Merged visible u-intervals of the projected edges that are horizontal at
/// drawing height `z` and carry the given role.
fn horizontal_spans(edges: &[ProjectedEdge2D], z: f64, role: ProjectedEdgeRole) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = edges
        .iter()
        .filter(|e| {
            e.role == role
                && (e.start[1] - z).abs() < 1e-6
                && (e.end[1] - z).abs() < 1e-6
                && (e.start[0] - e.end[0]).abs() > 1e-9
        })
        .map(|e| {
            let (a, b) = (e.start[0], e.end[0]);
            if a <= b { (a, b) } else { (b, a) }
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    merge_spans(spans)
}

fn merge_spans(mut spans: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in spans.drain(..) {
        match merged.last_mut() {
            Some(last) if lo <= last.1 + 1e-6 => last.1 = last.1.max(hi),
            _ => merged.push((lo, hi)),
        }
    }
    merged
}

fn assert_span(actual: &[(f64, f64)], expected: (f64, f64), what: &str) {
    assert_eq!(
        actual.len(),
        1,
        "{what}: expected one merged span {expected:?}, got {actual:?}"
    );
    assert!(
        (actual[0].0 - expected.0).abs() < 1e-6 && (actual[0].1 - expected.1).abs() < 1e-6,
        "{what}: expected {expected:?}, got {:?}",
        actual[0]
    );
}

#[test]
fn section_cut_fill_is_exact_closed_and_hlr_honest() {
    let mut project = Project::default();
    let wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(6., 0.),
            thickness: 0.3,
            height: 3.2,
        },
    );
    // A metal box behind the wall, sticking out above the wall top: below the
    // wall top it is hidden by the cut wall, above it must be drawn exactly.
    project.add(
        0,
        Material::Metal,
        Shape::Morph {
            spec: box_spec([2., 1., 0.], [4., 2., 4.5]),
        },
    );
    let vp = section_vp(1, (0., 0.), (6., 0.), 10., -0.5, 5.);
    let s = derive_section(&project, &vp).unwrap();
    assert!(s.hidden_line_removal);
    assert!(!s.truncated);
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    let stats = s.hlr.expect("HLR stats");
    assert!(stats.edges_after <= stats.edges_before);
    // The cap is the exact closed wall cross-section: 6 x 3.2 m.
    assert_eq!(s.cut_fills.len(), 1);
    assert_eq!(s.cut_fills[0].element_id, wall);
    let area: f64 = s.cut_fills[0].rings.iter().map(|r| polygon_area(r)).sum();
    assert!((area - 19.2).abs() < 1e-6, "cut fill area {area}");
    // Face-diagonal T-vertices may split the cap outline into more segments,
    // so assert the merged outline geometry instead of the raw edge count.
    assert!(s.cut_edge_count >= 4);
    assert_span(
        &horizontal_spans(&s.edges, 0., ProjectedEdgeRole::Cut),
        (0., 6.),
        "cut outline bottom",
    );
    assert_span(
        &horizontal_spans(&s.edges, 3.2, ProjectedEdgeRole::Cut),
        (0., 6.),
        "cut outline top",
    );
    assert_span(&vertical_spans(&s.edges, 0.), (0., 3.2), "cut outline left");
    assert_span(
        &vertical_spans(&s.edges, 6.),
        (0., 3.2),
        "cut outline right",
    );
    // The box behind the wall is split exactly at the wall top z=3.2:
    // visible above, hidden below.
    assert!(s.background_edge_count > 0);
    assert_span(
        &vertical_spans(&s.edges, 2.),
        (3.2, 4.5),
        "box left edge above wall",
    );
    assert_span(
        &vertical_spans(&s.edges, 4.),
        (3.2, 4.5),
        "box right edge above wall",
    );
    assert_span(
        &horizontal_spans(&s.edges, 4.5, ProjectedEdgeRole::Background),
        (2., 4.),
        "box top edge above wall",
    );
    let bounds = s.bounds_2d.expect("bounds");
    for (actual, expected) in bounds.iter().zip([[0., 0.], [6., 4.5]]) {
        for i in 0..2 {
            assert!((actual[i] - expected[i]).abs() < 1e-6, "{bounds:?}");
        }
    }
}

#[test]
fn elevation_hlr_hides_fully_occluded_box_and_splits_visible_edges_exactly() {
    let mut project = Project::default();
    let a = project.add(
        0,
        Material::Concrete,
        Shape::Morph {
            spec: box_spec([0., 2., 0.], [4., 3., 3.]),
        },
    );
    let b = project.add(
        0,
        Material::Timber,
        Shape::Morph {
            spec: box_spec([0.5, 7., 0.5], [3.5, 7.5, 2.5]),
        },
    );
    let c = project.add(
        0,
        Material::Metal,
        Shape::Morph {
            spec: box_spec([1., 5., 0.], [3., 6., 4.]),
        },
    );
    let vp = elevation_vp(1, (-1., 0.), (7., 0.), 10., -0.5, 5.);
    let s = derive_elevation(&project, &vp).unwrap();
    assert!(s.hidden_line_removal);
    assert!(!s.truncated);
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    assert_eq!(s.cut_edge_count, 0);
    // B sits strictly inside A's silhouette: every B edge must be gone.
    assert!(
        !s.edges.iter().any(|e| e.element_id == b),
        "fully occluded box B must leave no edge"
    );
    assert!(s.edges.iter().any(|e| e.element_id == a));
    assert!(s.edges.iter().any(|e| e.element_id == c));
    // C sticks out above A: its vertical edges at u=2 and u=4 are visible
    // exactly above A's top face, z in [3, 4].
    assert_span(&vertical_spans(&s.edges, 2.), (3., 4.), "C at u=2");
    assert_span(&vertical_spans(&s.edges, 4.), (3., 4.), "C at u=4");
    let stats = s.hlr.expect("HLR stats");
    assert!(stats.edges_after < stats.edges_before, "{stats:?}");
}

#[test]
fn section_window_hole_passes_background_exactly() {
    let mut project = Project::default();
    let wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(6., 0.),
            thickness: 0.3,
            height: 3.2,
        },
    );
    project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: wall,
            kind: OpeningKind::Window,
            width: 2.,
            height: 1.5,
            sill: 0.9,
            offset: 3.,
        },
    );
    let behind = project.add(
        0,
        Material::Metal,
        Shape::Morph {
            spec: box_spec([2.8, 4.85, 0.], [3.2, 5.15, 3.]),
        },
    );
    let vp = section_vp(1, (-1., 0.), (7., 0.), 10., -0.5, 5.);
    let s = derive_section(&project, &vp).unwrap();
    assert!(s.hidden_line_removal);
    assert!(!s.truncated);
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    // Cut fill keeps the real hole: 19.2 - 2 x 1.5.
    assert_eq!(s.cut_fills.len(), 1);
    assert_eq!(s.cut_fills[0].element_id, wall);
    let area: f64 = s.cut_fills[0].rings.iter().map(|r| polygon_area(r)).sum();
    assert!((area - 16.2).abs() < 1e-6, "cut fill area {area}");
    // Outer cap outline + window hole outline, possibly split by face-diagonal
    // T-vertices: assert the merged outline geometry, not the raw edge count.
    assert!(s.cut_edge_count >= 8);
    assert_span(
        &horizontal_spans(&s.edges, 0., ProjectedEdgeRole::Cut),
        (1., 7.),
        "outer cut bottom",
    );
    assert_span(
        &horizontal_spans(&s.edges, 3.2, ProjectedEdgeRole::Cut),
        (1., 7.),
        "outer cut top",
    );
    assert_span(
        &horizontal_spans(&s.edges, 0.9, ProjectedEdgeRole::Cut),
        (3., 5.),
        "hole bottom",
    );
    assert_span(
        &horizontal_spans(&s.edges, 2.4, ProjectedEdgeRole::Cut),
        (3., 5.),
        "hole top",
    );
    assert_span(&vertical_spans(&s.edges, 3.), (0.9, 2.4), "hole left");
    assert_span(&vertical_spans(&s.edges, 5.), (0.9, 2.4), "hole right");
    // The box behind the wall is visible exactly through the hole.
    assert!(
        s.edges.iter().any(|e| e.element_id == behind),
        "the box behind must be visible through the window hole"
    );
    assert_span(
        &vertical_spans(&s.edges, 3.8),
        (0.9, 2.4),
        "box front at u=3.8",
    );
    assert_span(
        &vertical_spans(&s.edges, 4.2),
        (0.9, 2.4),
        "box front at u=4.2",
    );
    for e in s.edges.iter().filter(|e| e.element_id == behind) {
        let lo = e.start[1].min(e.end[1]);
        let hi = e.start[1].max(e.end[1]);
        assert!(
            lo >= 0.9 - 1e-6 && hi <= 2.4 + 1e-6,
            "edge outside the hole: {e:?}"
        );
    }
}

#[test]
fn document_3d_convex_cube_shows_exactly_the_visible_edges() {
    let mut project = Project::default();
    let cube = project.add(
        0,
        Material::Metal,
        Shape::Morph {
            spec: box_spec([2., 2., 2.], [3., 3., 3.]),
        },
    );
    let vp = doc3d_vp(1, [8., 8., 8.], [-1., -1., -1.], 15.);
    let s = derive_document_3d(&project, &vp).unwrap();
    assert!(s.hidden_line_removal);
    assert!(!s.truncated);
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    assert_eq!(s.cut_edge_count, 0);
    assert!(s.cut_fills.is_empty());
    let stats = s.hlr.expect("HLR stats");
    assert_eq!(stats.occluder_triangles, 12);
    assert_eq!(stats.edges_before, 18);
    // 9 silhouette/corner box edges + 3 near-face diagonals survive; the far
    // corner edges and far-face diagonals are removed exactly.
    assert_eq!(s.background_edge_count, 12);
    assert!(stats.edges_after < stats.edges_before);
    assert!(s.edges.iter().all(|e| e.element_id == cube));
    assert!(s.bounds_2d.is_some());
}

#[test]
fn document_3d_canopy_hides_box_below_completely() {
    let mut project = Project::default();
    project.add(
        0,
        Material::Concrete,
        Shape::Morph {
            spec: box_spec([0., 0., 3.], [6., 6., 3.3]),
        },
    );
    let box_below = project.add(
        0,
        Material::Timber,
        Shape::Morph {
            spec: box_spec([1., 1., 0.], [2., 2., 2.5]),
        },
    );
    let vp = doc3d_vp(1, [3., 3., 10.], [0., -0.1, -1.], 15.);
    let s = derive_document_3d(&project, &vp).unwrap();
    assert!(s.hidden_line_removal);
    assert!(!s.truncated);
    assert!(
        !s.edges.iter().any(|e| e.element_id == box_below),
        "box under the canopy must be fully hidden"
    );
    let stats = s.hlr.expect("HLR stats");
    assert!(stats.edges_after < stats.edges_before, "{stats:?}");
    assert!(s.background_edge_count > 0);
}

#[test]
fn section_open_gdl_mesh_degrades_to_cut_outline_without_fill() {
    let mut project = Project::default();
    let definition = gsm::parse_xml(
        "Open quad",
        r#"<Symbol Version="46" MainGUID="30000000-0000-4000-8000-000000000001"><ParamSection><Parameters><Length Name="A"><Value>1</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[PLANE 4, 1,-1,0, 5,-1,0, 5,3,3, 1,3,3]]></Script_3D><Script_2D><![CDATA[RECT2 1,-1,4,4]]></Script_2D></Symbol>"#,
    )
    .unwrap();
    let instance = Instance {
        material_bindings: Default::default(),
        random_seed: 0,
        bundle: Arc::new(
            Bundle::new(
                definition,
                Default::default(),
                gsm::source::SourceIdentity {
                    path: "open-quad.gsm".into(),
                    sha256: "authored".into(),
                    converter_path: "unused".into(),
                    converter_sha256: "unused".into(),
                    container: None,
                },
            )
            .unwrap(),
        ),
        parameters: Default::default(),
        position: Point::default(),
        rotation_degrees: 0.,
        bottom_offset: 0.,
    };
    let quad = project.add(
        0,
        Material::Metal,
        Shape::GsmObject {
            spec: Box::new(instance),
        },
    );
    let vp = section_vp(1, (0., 0.), (6., 0.), 5., -0.5, 5.);
    let s = derive_section(&project, &vp).unwrap();
    // Honest degradation: the warning names the element, the fill is withheld,
    // the real cut outline is still drawn, and HLR still runs.
    assert_eq!(s.warnings.len(), 1, "{:?}", s.warnings);
    assert!(
        s.warnings[0].contains("open or non-watertight"),
        "{}",
        s.warnings[0]
    );
    assert!(
        s.warnings[0].contains(&format!("element {quad}")),
        "{}",
        s.warnings[0]
    );
    assert!(s.cut_fills.is_empty());
    assert!(s.hidden_line_removal);
    assert!(s.hlr.is_some());
    assert!(!s.truncated);
    // The quad crosses the cut plane y=0 at z=0.75, u in [1, 5].
    assert_span(
        &horizontal_spans(&s.edges, 0.75, ProjectedEdgeRole::Cut),
        (1., 5.),
        "degraded cut outline",
    );
    assert!(s.background_edge_count > 0);
}

#[test]
fn over_budget_scene_skips_hlr_and_truncates_edges_honestly() {
    let mut project = Project::default();
    // Tilted prisms: all 18 edges per prism project to distinct 2D segments,
    // so the MAX_PROJECTED_EDGES cap is reached with every candidate unique.
    for i in 0..11_000u64 {
        let cx = 2.5 + 2.5 * i as f64;
        project.add(
            0,
            Material::Concrete,
            Shape::Morph {
                spec: tilted_prism_spec(cx, 1., 1., 1.),
            },
        );
    }
    let vp = section_vp(1, (0., 0.), (27502., 0.), 10., -0.5, 2.);
    let started = Instant::now();
    let s = derive_section(&project, &vp).unwrap();
    let elapsed = started.elapsed();
    println!("over-budget derivation of 11000 prisms: {elapsed:?}");
    assert!(elapsed.as_secs() < 60, "regression: {elapsed:?}");
    assert!(
        !s.hidden_line_removal,
        "HLR must be skipped above the triangle budget"
    );
    assert!(s.hlr.is_none());
    assert!(s.truncated);
    assert!(
        s.warnings
            .iter()
            .any(|w| w.contains("132000 clipped triangles exceed the 120000 triangle budget")),
        "{:?}",
        s.warnings
    );
    assert_eq!(s.background_edge_count, MAX_PROJECTED_EDGES);
    assert_eq!(s.edges.len(), MAX_PROJECTED_EDGES);
    assert_eq!(s.cut_edge_count, 0);
    assert!(s.cut_fills.is_empty());
}

#[test]
fn startup_villa_section_and_document_benchmark() {
    let project = storage::startup_example();
    // A section line crossing the villa plan mid-building: y=5 straddles the
    // ground-floor walls (walls live in y in [0.1, 9.9]).
    let sec_vp = section_vp(1, (-2., 5.), (18., 5.), 45., -2., 20.);
    let started = Instant::now();
    let s = derive_section(&project, &sec_vp).unwrap();
    let section_elapsed = started.elapsed();
    let before = s.hlr.map(|h| h.edges_before).unwrap_or(0);
    println!(
        "villa section: {section_elapsed:?}, background edges {}, before HLR {before}",
        s.background_edge_count
    );
    assert!(s.hidden_line_removal);
    assert!(!s.truncated);
    let stats = s.hlr.expect("HLR stats");
    assert!(stats.edges_before > 0);
    assert!(stats.edges_after <= stats.edges_before);
    assert!(!s.cut_fills.is_empty());
    assert!(s.background_edge_count > 0);
    assert!(
        section_elapsed.as_secs() < 60,
        "regression: {section_elapsed:?}"
    );

    let doc_vp = doc3d_vp(2, [21., -45., 40.], [0., 1., -0.35], 60.);
    let started = Instant::now();
    let d = derive_document_3d(&project, &doc_vp).unwrap();
    let doc_elapsed = started.elapsed();
    println!(
        "villa 3D document: {doc_elapsed:?}, background edges {}",
        d.background_edge_count
    );
    assert!(d.hidden_line_removal);
    assert!(!d.truncated);
    assert!(d.hlr.is_some());
    assert!(d.background_edge_count > 0);
    assert!(doc_elapsed.as_secs() < 60, "regression: {doc_elapsed:?}");
}

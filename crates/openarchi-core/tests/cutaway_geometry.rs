use geo::TriangulateEarcut;
use glam::DVec3;
use openarchi_core::{
    cutaway::CuttingPlane,
    cutaway_geometry::{CutawayMesh, SurfaceOrigin, clip_mesh},
    derived_geometry::{SurfaceMesh, inspect_closed_surface},
};

fn plane(id: u64, normal: [f64; 3], offset_m: f64) -> CuttingPlane {
    CuttingPlane {
        id,
        normal,
        offset_m,
    }
}
fn extrude(outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>], z: [f64; 2]) -> SurfaceMesh {
    let ring = |points: &[[f64; 2]]| {
        let mut points = points.to_vec();
        points.push(points[0]);
        geo::LineString::from(points)
    };
    let poly = geo::Polygon::new(ring(outer), holes.iter().map(|h| ring(h)).collect());
    let mut mesh = SurfaceMesh::default();
    let at = |p: geo::Coord, h| DVec3::new(p.x, p.y, h);
    for t in poly.earcut_triangles() {
        let mut t = t.to_array();
        if (t[1].x - t[0].x) * (t[2].y - t[0].y) - (t[1].y - t[0].y) * (t[2].x - t[0].x) < 0. {
            t.swap(1, 2);
        }
        mesh.triangles
            .push([at(t[0], z[0]), at(t[2], z[0]), at(t[1], z[0])]);
        mesh.triangles.push(t.map(|p| at(p, z[1])));
    }
    for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
        for pair in ring.0.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            mesh.triangles.extend([
                [at(a, z[0]), at(b, z[0]), at(b, z[1])],
                [at(a, z[0]), at(b, z[1]), at(a, z[1])],
            ]);
            mesh.edges.extend([
                [at(a, z[0]), at(b, z[0])],
                [at(a, z[1]), at(b, z[1])],
                [at(a, z[0]), at(a, z[1])],
            ]);
        }
    }
    mesh
}
fn cube() -> SurfaceMesh {
    extrude(&[[0., 0.], [2., 0.], [2., 2.], [0., 2.]], &[], [0., 2.])
}
fn volume(mesh: &CutawayMesh) -> f64 {
    let origin = mesh.triangles.first().map_or(DVec3::ZERO, |t| t.points[0]);
    mesh.triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.points.map(|p| p - origin);
            a.dot(b.cross(c)) / 6.
        })
        .sum()
}
fn cap_area(mesh: &CutawayMesh, id: u64) -> f64 {
    mesh.triangles
        .iter()
        .filter(|t| t.source == SurfaceOrigin::Cap(id))
        .map(|t| {
            let [a, b, c] = t.points;
            (b - a).cross(c - a).length() * 0.5
        })
        .sum()
}
fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-7, "{actual} != {expected}");
}
fn no_cap_at(mesh: &CutawayMesh, p: DVec3) {
    for t in mesh
        .triangles
        .iter()
        .filter(|t| matches!(t.source, SurfaceOrigin::Cap(_)))
    {
        let [a, b, c] = t.points;
        let n = (b - a).cross(c - a);
        if n.dot(p - a).abs() > 1e-8 {
            continue;
        }
        let values = [
            (b - a).cross(p - a).dot(n),
            (c - b).cross(p - b).dot(n),
            (a - c).cross(p - c).dot(n),
        ];
        assert!(
            values.iter().any(|&v| v < -1e-10),
            "cap covered empty point {p:?}"
        );
    }
}
#[test]
fn axial_cap_is_closed_outward_and_preserves_source() {
    let source = cube();
    let before = source.clone();
    let result = clip_mesh(&source, &[plane(10, [1., 0., 0.], 1.)], true).unwrap();
    close(volume(&result), 4.);
    close(cap_area(&result, 10), 4.);
    assert_eq!(source, before);
    assert!(
        result
            .triangles
            .iter()
            .all(|t| t.points.iter().all(|p| p.x <= 1. + 1e-8))
    );
    for t in result
        .triangles
        .iter()
        .filter(|t| t.source == SurfaceOrigin::Cap(10))
    {
        assert!(
            (t.points[1] - t.points[0])
                .cross(t.points[2] - t.points[0])
                .x
                > 0.
        );
    }
    inspect_closed_surface(&result.surface_mesh().triangles).unwrap();
    assert_eq!(result.edges.len(), result.edge_sources.len());
    assert!(
        result
            .edge_sources
            .iter()
            .any(|s| *s == SurfaceOrigin::Cap(10))
    );
    for (edge, source) in result.edges.iter().zip(&result.edge_sources) {
        if let SurfaceOrigin::Input(i) = source {
            let original = before.edges[*i];
            let direction = original[1] - original[0];
            assert!(
                edge.iter()
                    .all(|p| direction.cross(*p - original[0]).length() < 1e-8)
            );
        }
    }
    assert!(result.edges.iter().all(|[a, b]| {
        if a.x == 1. && b.x == 1. {
            ((b.y - a.y).abs() < 1e-8) || ((b.z - a.z).abs() < 1e-8)
        } else {
            true
        }
    }));
}
#[test]
fn oblique_multi_plane_cuts_keep_cap_ids_and_volume() {
    let source = cube();
    let n = 1. / 3_f64.sqrt();
    let diagonal = clip_mesh(&source, &[plane(1, [n, n, n], 3. * n)], true).unwrap();
    close(volume(&diagonal), 4.);
    close(cap_area(&diagonal, 1), 3. * 3_f64.sqrt());
    inspect_closed_surface(&diagonal.surface_mesh().triangles).unwrap();
    let planes = [
        plane(1, [1., 0., 0.], 1.),
        plane(2, [0., 1., 0.], 1.),
        plane(3, [0., 0., 1.], 1.),
    ];
    let result = clip_mesh(&source, &planes, true).unwrap();
    close(volume(&result), 1.);
    for id in 1..=3 {
        close(cap_area(&result, id), 1.);
        assert!(
            result
                .edge_sources
                .iter()
                .any(|s| *s == SurfaceOrigin::Cap(id))
        );
    }
    for t in &result.triangles {
        if let SurfaceOrigin::Input(i) = t.source {
            assert!(i < source.triangles.len());
        }
    }
    inspect_closed_surface(&result.surface_mesh().triangles).unwrap();
}
#[test]
fn holes_and_concavity_never_get_filled_by_a_convex_cap() {
    let outer = [[0., 0.], [4., 0.], [4., 4.], [0., 4.]];
    let holes = vec![vec![[1., 1.], [1., 3.], [3., 3.], [3., 1.]]];
    let source = extrude(&outer, &holes, [0., 2.]);
    let result = clip_mesh(&source, &[plane(1, [0., 0., 1.], 1.)], true).unwrap();
    close(volume(&result), 12.);
    close(cap_area(&result, 1), 12.);
    no_cap_at(&result, DVec3::new(2., 2., 1.));
    inspect_closed_surface(&result.surface_mesh().triangles).unwrap();
    let concave = extrude(
        &[
            [0., 0.],
            [4., 0.],
            [4., 4.],
            [3., 4.],
            [3., 1.],
            [1., 1.],
            [1., 4.],
            [0., 4.],
        ],
        &[],
        [0., 2.],
    );
    let result = clip_mesh(&concave, &[plane(1, [0., 0., 1.], 1.)], true).unwrap();
    close(volume(&result), 10.);
    close(cap_area(&result, 1), 10.);
    no_cap_at(&result, DVec3::new(2., 2., 1.));
    let separated = clip_mesh(&concave, &[plane(1, [0., -1., 0.], -2.)], true).unwrap();
    close(volume(&separated), 8.);
    close(cap_area(&separated, 1), 4.);
    no_cap_at(&separated, DVec3::new(2., 2., 1.));
    inspect_closed_surface(&separated.surface_mesh().triangles).unwrap();
}
#[test]
fn disconnected_and_vertex_touching_components_have_separate_caps() {
    for shift in [[3., 0.], [1., 1.]] {
        let mut source = extrude(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.]], &[], [0., 1.]);
        let mut second = extrude(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.]], &[], [0., 1.]);
        for p in second
            .triangles
            .iter_mut()
            .flatten()
            .chain(second.edges.iter_mut().flatten())
        {
            *p += DVec3::new(shift[0], shift[1], 0.);
        }
        source.triangles.extend(second.triangles);
        source.edges.extend(second.edges);
        let result = clip_mesh(&source, &[plane(1, [0., 0., 1.], 0.5)], true).unwrap();
        close(volume(&result), 1.);
        close(cap_area(&result, 1), 2.);
        if shift[0] == 3. {
            no_cap_at(&result, DVec3::new(2., 0.5, 0.5));
        }
    }
}

#[test]
fn nested_outward_solids_are_rejected_instead_of_becoming_a_false_hole() {
    let mut source = cube();
    let nested = extrude(
        &[[0.5, 0.5], [1.5, 0.5], [1.5, 1.5], [0.5, 1.5]],
        &[],
        [0.5, 1.5],
    );
    source.triangles.extend(nested.triangles);
    source.edges.extend(nested.edges);
    let before = source.clone();
    let error = clip_mesh(&source, &[plane(1, [0., 0., 1.], 1.)], true).unwrap_err();
    assert!(error.contains("material shells"), "{error}");
    assert_eq!(source, before);
}
#[test]
fn coplanar_tangent_vertex_and_empty_intersections_are_stable() {
    let source = cube();
    let same = clip_mesh(&source, &[plane(1, [0., 0., 1.], 2.)], true).unwrap();
    close(volume(&same), 8.);
    close(cap_area(&same, 1), 0.);
    assert_eq!(same.edges, source.edges);
    assert_eq!(
        same.edge_sources,
        (0..source.edges.len())
            .map(SurfaceOrigin::Input)
            .collect::<Vec<_>>()
    );
    let empty = clip_mesh(&source, &[plane(1, [0., 0., 1.], 0.)], true).unwrap();
    assert!(empty.triangles.is_empty());
    assert!(empty.edges.is_empty());
    assert!(empty.edge_sources.is_empty());
    let empty = clip_mesh(
        &source,
        &[plane(1, [1., 0., 0.], 0.5), plane(2, [-1., 0., 0.], -1.5)],
        true,
    )
    .unwrap();
    assert!(empty.triangles.is_empty());
    let n = 1. / 3_f64.sqrt();
    let tetra = clip_mesh(&source, &[plane(1, [n, n, n], n)], true).unwrap();
    close(volume(&tetra), 1. / 6.);
    close(cap_area(&tetra, 1), 3_f64.sqrt() / 2.);
    inspect_closed_surface(&tetra.surface_mesh().triangles).unwrap();
    let edge = clip_mesh(&source, &[plane(1, [1., 1., 0.], 2.)], true).unwrap();
    close(volume(&edge), 4.);
    inspect_closed_surface(&edge.surface_mesh().triangles).unwrap();
}
#[test]
fn thin_geometry_and_large_coordinate_translation_keep_metric_results() {
    let source = extrude(
        &[[0., 0.], [0.00001, 0.], [0.00001, 1.], [0., 1.]],
        &[],
        [0., 1.],
    );
    let thin = clip_mesh(&source, &[plane(1, [1., 0., 0.], 0.000005)], true).unwrap();
    assert!((volume(&thin) - 0.000005).abs() < 1e-12);
    let shift = DVec3::new(100_000_000., -100_000_000., 50_000_000.);
    let mut source = cube();
    for p in source
        .triangles
        .iter_mut()
        .flatten()
        .chain(source.edges.iter_mut().flatten())
    {
        *p += shift;
    }
    let result = clip_mesh(&source, &[plane(1, [1., 0., 0.], shift.x + 1.)], true).unwrap();
    close(volume(&result), 4.);
    close(cap_area(&result, 1), 4.);
    assert!(
        result
            .triangles
            .iter()
            .flat_map(|t| t.points)
            .all(|p| p.is_finite())
    );
    let n = 1. / 3_f64.sqrt();
    let translated = clip_mesh(
        &source,
        &[plane(2, [n, n, n], n * (shift.element_sum() + 3.))],
        true,
    )
    .unwrap();
    close(volume(&translated), 4.);
    close(cap_area(&translated, 2), 3. * 3_f64.sqrt());
    inspect_closed_surface(&translated.surface_mesh().triangles).unwrap();
}
#[test]
fn open_slices_require_explicit_uncapped_mode_and_invalid_data_is_rejected() {
    let source = SurfaceMesh {
        triangles: vec![[
            DVec3::new(-1., 0., 0.),
            DVec3::new(1., 0., 0.),
            DVec3::new(0., 1., 0.),
        ]],
        edges: vec![[DVec3::new(-1., 0., 0.), DVec3::new(1., 0., 0.)]],
    };
    let cut = plane(1, [1., 0., 0.], 0.);
    assert!(
        clip_mesh(&source, &[cut.clone()], true)
            .unwrap_err()
            .contains("open")
    );
    let open = clip_mesh(&source, &[cut], false).unwrap();
    assert!(!open.triangles.is_empty());
    assert!(
        open.triangles
            .iter()
            .all(|t| matches!(t.source, SurfaceOrigin::Input(0)))
    );
    close(open.edges[0][1].x, 0.);
    assert!(clip_mesh(&source, &[plane(1, [0., 0., 0.], 0.)], false).is_err());
    assert!(clip_mesh(&source, &[plane(1, [1., 0., 0.], f64::NAN)], false).is_err());
    let bad = SurfaceMesh {
        triangles: vec![[DVec3::splat(f64::NAN); 3]],
        edges: vec![],
    };
    assert!(clip_mesh(&bad, &[], false).is_err());
    let untouched = clip_mesh(&source, &[], false).unwrap();
    assert_eq!(untouched.surface_mesh(), source);
    let overflow = SurfaceMesh {
        triangles: vec![[
            DVec3::new(f64::MAX, 0., 0.),
            DVec3::new(-f64::MAX, 0., 0.),
            DVec3::new(0., 1., 0.),
        ]],
        edges: vec![],
    };
    assert!(clip_mesh(&overflow, &[], false).is_err());
}

#[test]
fn shared_holed_prism_caps_conform_to_source_boundary_tessellation() {
    use openarchi_core::{
        concept_mass::ConceptMassSpec,
        editor::Editor,
        model::{Material, Point, Project, Shape},
    };
    let ring = |x, y, w, h| {
        [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
            .map(|(x, y)| Point::new(x, y))
            .to_vec()
    };
    let mut project = Project::default();
    project.add(
        0,
        Material::Concrete,
        Shape::ConceptMass {
            spec: ConceptMassSpec {
                outline: ring(0., 0., 8., 6.),
                holes: vec![ring(2., 2., 2., 2.)],
                height: 6.,
                bottom_offset: 0.,
                arcs: vec![],
                hole_arcs: vec![],
                deformation: vec![],
                polyhedron: None,
                exclude_from_gfa: false,
                imported_open_surface: false,
            },
        },
    );
    let editor = Editor::new(project);
    let source = editor
        .geometry_source(editor.project.elements[0].id)
        .unwrap();
    let mesh = source.source.view_surface_mesh(None, None).unwrap();
    let result = clip_mesh(&mesh, &[plane(1, [0., 0., 1.], 3.)], true).unwrap();
    inspect_closed_surface(&result.surface_mesh().triangles).unwrap();
    close(volume(&result), 132.);
    no_cap_at(&result, DVec3::new(3., 3., 3.));
}

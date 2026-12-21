//! Display/query adapters for view cutting. Source geometry remains authoritative.
use crate::{
    derivation_cache::GeometrySource,
    derived_geometry::{GeometryDiagnostic, SurfaceMesh},
    geometry::{Camera, ModelViewFilter},
    model::Point,
};
use glam::DVec3;

/// A Morph remains its true closed surface. Convex marquee prisms and Z slabs
/// become halfspaces; cap_mesh derives nested slice rings, never a convex hull.
/// Concave marquees require a separate boolean implementation and refuse here.
pub fn clip_closed_surface(
    source: &SurfaceMesh,
    polygon: Option<&[Point]>,
    range: Option<(f64, f64)>,
) -> Result<SurfaceMesh, String> {
    use crate::cutaway::CuttingPlane;
    crate::geometry_validation::validate_clip_context(polygon, range)?;
    let mut planes = Vec::new();
    if let Some(mut ring) = polygon {
        if ring.first() == ring.last() {
            ring = &ring[..ring.len() - 1];
        }
        if ring.len() > 64 {
            return Err("Solid clipping supports at most 64 convex marquee edges".into());
        }
        let sign = crate::geometry::polygon_area(ring).signum();
        for i in 0..ring.len() {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            if ring
                .iter()
                .any(|p| (dx * (p.y - a.y) - dy * (p.x - a.x)) * sign < 0.)
            {
                return Err("Solid clipping by a concave marquee is unsupported; no convex hull substitution is made".into());
            }
            let normal = [dy * sign, -dx * sign, 0.];
            planes.push(CuttingPlane::new(
                planes.len() as u64 + 1,
                normal,
                normal[0] * a.x + normal[1] * a.y,
            )?);
        }
    }
    if let Some((a, b)) = range {
        let (lo, hi) = (a.min(b), a.max(b));
        if lo == hi {
            return Ok(SurfaceMesh::default());
        }
        planes.push(CuttingPlane::new(
            planes.len() as u64 + 1,
            [0., 0., -1.],
            -lo,
        )?);
        planes.push(CuttingPlane::new(
            planes.len() as u64 + 1,
            [0., 0., 1.],
            hi,
        )?);
    }
    if planes.is_empty() {
        return Ok(source.clone());
    }
    let mesh = crate::cutaway_geometry::clip_mesh(source, &planes, true)?.surface_mesh();
    if mesh.triangles.len() > 65536 {
        return Err("Clipped surface exceeds its 65536 triangle display budget".into());
    }
    if !mesh.triangles.is_empty() {
        crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
    }
    Ok(mesh)
}

pub fn clip_morph_mesh(
    snapshot: &crate::morph::MorphSnapshot,
    polygon: Option<&[Point]>,
    range: Option<(f64, f64)>,
) -> Result<SurfaceMesh, String> {
    clip_closed_surface(&snapshot.mesh, polygon, range)
}

#[cfg(any(test, feature = "test-support"))]
pub fn morph_tube_test_spec() -> crate::morph::MorphSpec {
    // A 4x4 square tube, 2m high, with a true 2x2 through-hole: V=24m³.
    let ring = [
        [0., 0.],
        [4., 0.],
        [4., 4.],
        [0., 4.],
        [1., 1.],
        [3., 1.],
        [3., 3.],
        [1., 3.],
    ];
    let vertices = [0., 2.]
        .into_iter()
        .flat_map(|z| ring.iter().map(move |p| [p[0], p[1], z]))
        .collect();
    let mut faces = Vec::new();
    for [a, b, c, d] in [[0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]] {
        for [a, b, c] in [[a, b, c], [a, c, d]] {
            faces.push([a, c, b]);
            faces.push([a + 8, b + 8, c + 8]);
        }
    }
    for boundary in [[0, 1, 2, 3], [4, 7, 6, 5]] {
        for i in 0..4 {
            let (a, b) = (boundary[i], boundary[(i + 1) % 4]);
            faces.push([a, b, b + 8]);
            faces.push([a, b + 8, a + 8]);
        }
    }
    crate::morph::MorphSpec { vertices, faces }
}

#[cfg(test)]
mod morph_clip_tests {
    use super::*;

    #[test]
    fn morph_clip_retains_real_tunnel_and_closed_caps_without_a_hull() {
        let source = morph_tube_test_spec().snapshot(0.).unwrap();
        let horizontal = clip_morph_mesh(&source, None, Some((0., 1.))).unwrap();
        let metrics =
            crate::derived_geometry::inspect_closed_surface(&horizontal.triangles).unwrap();
        assert!((metrics.signed_volume_m3 - 12.).abs() < 1e-8);
        assert_eq!(
            crate::morph::ray_hit_mesh(&horizontal, DVec3::new(2., 2., 3.), -DVec3::Z).unwrap(),
            None
        );
        let clip = crate::geometry::rectangle_polygon(Point::new(-1., -1.), Point::new(2., 5.));
        for clip in [clip.clone(), clip.into_iter().rev().collect()] {
            let vertical = clip_morph_mesh(&source, Some(&clip), None).unwrap();
            let metrics =
                crate::derived_geometry::inspect_closed_surface(&vertical.triangles).unwrap();
            assert!((metrics.signed_volume_m3 - 12.).abs() < 1e-8);
            let distance = crate::morph::ray_hit_mesh(&vertical, DVec3::new(3., 2., 1.), -DVec3::X)
                .unwrap()
                .unwrap();
            assert!(
                (distance - 2.).abs() < 1e-8,
                "The cap at x=2 must not close the tunnel"
            );
        }
        assert!(
            clip_morph_mesh(&source, None, Some((1., 1.)))
                .unwrap()
                .triangles
                .is_empty()
        );
        let reverse = clip_morph_mesh(&source, None, Some((1., 0.))).unwrap();
        assert_eq!(reverse, horizontal);
    }

    #[test]
    fn morph_concave_marquee_refuses_instead_of_convexifying_it() {
        let source = morph_tube_test_spec().snapshot(0.).unwrap();
        let p = Point::new;
        let concave = [
            p(-1., -1.),
            p(5., -1.),
            p(5., 1.),
            p(1., 1.),
            p(1., 5.),
            p(-1., 5.),
        ];
        assert!(
            clip_morph_mesh(&source, Some(&concave), None)
                .unwrap_err()
                .contains("concave")
        );
        assert_eq!(clip_morph_mesh(&source, None, None).unwrap(), source.mesh);
    }
}

impl GeometrySource {
    /// The existing selectable surface, including the established opening proxy.
    /// No cutaway state is stored in this snapshot.
    pub fn view_surface_mesh(
        &self,
        polygon: Option<&[Point]>,
        range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, GeometryDiagnostic> {
        crate::geometry_validation::validate_clip_context(polygon, range)
            .map_err(|m| self.cutaway_error(m))?;
        let clipped = polygon.is_some() || range.is_some();
        Ok(match self {
            Self::Morph(g) => {
                clip_morph_mesh(&g.geometry, polygon, range).map_err(|m| self.cutaway_error(m))?
            }
            Self::GsmObject(g) => g.clipped(polygon, range)?,
            Self::Wall(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|m| self.cutaway_error(m))?,
            Self::Opening(g) => g
                .geometry
                .clipped_proxy(polygon, range)
                .map_err(|m| self.cutaway_error(m))?,
            Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => {
                if clipped {
                    let cover;
                    let polygon = if let Some(p) = polygon {
                        p
                    } else {
                        let [lo, hi] = g.bounds;
                        cover = vec![
                            Point::new(lo.x, lo.y),
                            Point::new(hi.x, lo.y),
                            Point::new(hi.x, hi.y),
                            Point::new(lo.x, hi.y),
                        ];
                        &cover
                    };
                    let mesh = g.clipped(polygon, range)?;
                    let edges = mesh.edges.clone();
                    SurfaceMesh {
                        triangles: mesh.triangles().collect(),
                        edges,
                    }
                } else {
                    SurfaceMesh {
                        triangles: g.triangles().collect(),
                        edges: g.edges.clone(),
                    }
                }
            }
            Self::Roof(g) => {
                if clipped {
                    g.clipped(polygon, range)?.mesh
                } else {
                    g.geometry.mesh.clone()
                }
            }
            Self::Beam(g) => {
                if clipped {
                    g.clipped(polygon, range)?.mesh
                } else {
                    g.geometry.mesh.clone()
                }
            }
            Self::Column(g) => {
                if clipped {
                    g.clipped(polygon, range)?.mesh
                } else {
                    g.geometry.mesh.clone()
                }
            }
            Self::Stair(g) => {
                if clipped {
                    g.clipped(polygon, range)?.geometry.mesh
                } else {
                    SurfaceMesh {
                        triangles: g.geometry.source.triangles.clone(),
                        edges: g.geometry.source.edges.clone(),
                    }
                }
            }
            Self::Ramp(g) => {
                if clipped {
                    g.clipped(polygon, range)?.mesh
                } else {
                    SurfaceMesh {
                        triangles: g.geometry.source.triangles.clone(),
                        edges: g.geometry.source.edges.clone(),
                    }
                }
            }
            Self::VoidOpening(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::WallEnd(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::CornerWindow(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::Skylight(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::Mesh(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::Shell(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::CurtainWall(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::Lamp(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::Railing(g) => g
                .geometry
                .clipped(polygon, range)
                .map_err(|message| self.cutaway_error(message))?,
            Self::Polyline(_) | Self::Drafting(_) => SurfaceMesh::default(),
        })
    }

    fn cutaway_error(&self, message: String) -> GeometryDiagnostic {
        GeometryDiagnostic::error(
            self.identity().element_id,
            "CUTAWAY_DISPLAY_INVALID",
            "cutaway",
            message,
        )
    }

    pub fn cutaway_mesh(
        &self,
        polygon: Option<&[Point]>,
        range: Option<(f64, f64)>,
        planes: &[crate::cutaway::CuttingPlane],
    ) -> Result<crate::cutaway_geometry::CutawayMesh, GeometryDiagnostic> {
        if let Self::Railing(g) = self {
            // Overlapping railing members are independent closed solids, not a
            // boolean union. Cap each member before combining display results.
            let mut out = crate::cutaway_geometry::CutawayMesh::default();
            let mut triangle_base = 0;
            let mut edge_base = 0;
            for component in &g.geometry.components {
                let mesh = component
                    .clipped(polygon, range)
                    .map_err(|message| self.cutaway_error(message))?;
                let clipped = crate::cutaway_geometry::clip_mesh(&mesh, planes, true)
                    .map_err(|message| self.cutaway_error(message))?;
                extend_clip(&mut out, clipped, triangle_base, edge_base);
                triangle_base += mesh.triangles.len();
                edge_base += mesh.edges.len();
            }
            return Ok(out);
        }
        if let Self::Opening(g) = self {
            let mesh = g
                .geometry
                .clipped_void_proxy(polygon, range)
                .map_err(|m| self.cutaway_error(m))?;
            let mut out = crate::cutaway_geometry::clip_mesh(&mesh, planes, true)
                .map_err(|m| self.cutaway_error(m))?;
            let mut triangle_base = mesh.triangles.len();
            let mut edge_base = mesh.edges.len();
            for (_, part) in &g.geometry.joinery {
                let mesh = part
                    .clipped(polygon, range)
                    .map_err(|m| self.cutaway_error(m))?;
                let clipped = crate::cutaway_geometry::clip_mesh(&mesh, planes, true)
                    .map_err(|m| self.cutaway_error(m))?;
                extend_clip(&mut out, clipped, triangle_base, edge_base);
                triangle_base += mesh.triangles.len();
                edge_base += mesh.edges.len();
            }
            return Ok(out);
        }
        let mesh = self.view_surface_mesh(polygon, range)?;
        crate::cutaway_geometry::clip_mesh(&mesh, planes, true).map_err(|m| self.cutaway_error(m))
    }

    /// Opening holes remain selectable, but cannot invent a physical plane for
    /// defining a new cut: use their actual frames and glass here.
    fn definition_cutaway_mesh(
        &self,
        polygon: Option<&[Point]>,
        range: Option<(f64, f64)>,
        planes: &[crate::cutaway::CuttingPlane],
    ) -> Result<crate::cutaway_geometry::CutawayMesh, GeometryDiagnostic> {
        if let Self::Opening(g) = self {
            let mut out = crate::cutaway_geometry::CutawayMesh::default();
            let mut triangle_base = 0;
            let mut edge_base = 0;
            for (_, part) in &g.geometry.joinery {
                let mesh = part
                    .clipped(polygon, range)
                    .map_err(|m| self.cutaway_error(m))?;
                let clipped = crate::cutaway_geometry::clip_mesh(&mesh, planes, true)
                    .map_err(|m| self.cutaway_error(m))?;
                extend_clip(&mut out, clipped, triangle_base, edge_base);
                triangle_base += mesh.triangles.len();
                edge_base += mesh.edges.len();
            }
            if let Some(pane) = &g.geometry.pane {
                let mesh = pane
                    .clipped(polygon, range)
                    .map_err(|m| self.cutaway_error(m))?;
                let cap =
                    pane.representation == crate::opening_geometry::PaneRepresentation::DisplayBox;
                let clipped = crate::cutaway_geometry::clip_mesh(&mesh, planes, cap)
                    .map_err(|m| self.cutaway_error(m))?;
                extend_clip(&mut out, clipped, triangle_base, edge_base);
            }
            Ok(out)
        } else {
            self.cutaway_mesh(polygon, range, planes)
        }
    }
}

fn extend_clip(
    out: &mut crate::cutaway_geometry::CutawayMesh,
    mut piece: crate::cutaway_geometry::CutawayMesh,
    triangle_base: usize,
    edge_base: usize,
) {
    use crate::cutaway_geometry::SurfaceOrigin;
    for triangle in &mut piece.triangles {
        if let SurfaceOrigin::Input(index) = &mut triangle.source {
            *index += triangle_base;
        }
    }
    for source in &mut piece.edge_sources {
        if let SurfaceOrigin::Input(index) = source {
            *index += edge_base;
        }
    }
    out.triangles.extend(piece.triangles);
    out.edges.extend(piece.edges);
    out.edge_sources.extend(piece.edge_sources);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutawayDefinitionHit {
    pub element_id: u64,
    pub position_m: DVec3,
    pub normal: [f64; 3],
    pub edge_m: Option<[[f64; 3]; 2]>,
}

impl Camera {
    /// A real visible face and, near an authored display edge, its rotation axis.
    pub fn cutaway_definition_hit_cached(
        &self,
        read: &mut crate::derivation_cache::GeometryRead<'_>,
        ndc: [f64; 2],
        aspect: f64,
        filter: ModelViewFilter<'_>,
    ) -> Result<Option<CutawayDefinitionHit>, GeometryDiagnostic> {
        self.cutaway_definition_hit_cached_with_cutaway(read, ndc, aspect, filter, None)
    }
    /// Uses the same optional preview document as rendering; never writes the project.
    pub fn cutaway_definition_hit_cached_with_cutaway(
        &self,
        read: &mut crate::derivation_cache::GeometryRead<'_>,
        ndc: [f64; 2],
        aspect: f64,
        filter: ModelViewFilter<'_>,
        preview: Option<&crate::cutaway::CutawayDocument>,
    ) -> Result<Option<CutawayDefinitionHit>, GeometryDiagnostic> {
        if !aspect.is_finite() || aspect <= 0. || ndc.iter().any(|v| !v.is_finite()) {
            return Err(GeometryDiagnostic::error(
                0,
                "INVALID_INPUT_VIEWPORT",
                "cutaway",
                "Invalid cutaway definition ray",
            ));
        }
        let inv = self.matrix(aspect).inverse();
        let origin = inv.project_point3(DVec3::new(ndc[0], ndc[1], 0.));
        let direction = (inv.project_point3(DVec3::new(ndc[0], ndc[1], 1.)) - origin).normalize();
        let area = filter.clip_area();
        crate::geometry_validation::validate_clip_context(
            area.map(|a| a.vertices.as_slice()),
            area.and_then(|a| a.z_range),
        )
        .map_err(|m| GeometryDiagnostic::error(0, "INVALID_VIEW_CLIP", "cutaway", m))?;
        let project = read.project();
        let cutaway = preview.unwrap_or(&project.plan_options.cutaway);
        cutaway.validate().map_err(|message| {
            GeometryDiagnostic::error(0, "CUTAWAY_STATE_INVALID", "cutaway", message)
        })?;
        let planes = cutaway.active_planes();
        let mut best = None;
        let mut nearest = f64::INFINITY;
        for e in &project.elements {
            if !read.model_includes_valid_clip(e.id, filter)? {
                continue;
            }
            let handle = read.source(e.id)?;
            let Ok(clipped) = handle.source.definition_cutaway_mesh(
                area.map(|a| a.vertices.as_slice()),
                area.and_then(|a| a.z_range),
                planes,
            ) else {
                continue;
            };
            for triangle in &clipped.triangles {
                let [a, b, c] = triangle.points;
                let Some(t) = crate::geometry::ray_triangle(origin, direction, a, b, c) else {
                    continue;
                };
                if t >= nearest {
                    continue;
                }
                let point = origin + direction * t;
                let edge = clipped
                    .edges
                    .iter()
                    .filter_map(|&[a, b]| {
                        let d = b - a;
                        if d.length_squared() == 0. {
                            return None;
                        }
                        let q = a + d * ((point - a).dot(d) / d.length_squared()).clamp(0., 1.);
                        Some((point.distance(q), [a.to_array(), b.to_array()]))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .filter(|(distance, _)| *distance <= self.vertical_span(aspect) * 0.008)
                    .map(|(_, edge)| edge);
                nearest = t;
                best = Some(CutawayDefinitionHit {
                    element_id: e.id,
                    position_m: point,
                    normal: (b - a).cross(c - a).normalize().to_array(),
                    edge_m: edge,
                });
            }
        }
        Ok(best)
    }
}

//! Original Design Mesh (solid terrain body) element with per-vertex Z elevations
//! and solid skirt down to a flat base plane.
use crate::{
    derived_geometry::{GeometryDiagnostic, GeometryIdentity, SurfaceMesh},
    model::{Element, Point, Project, Shape},
};
use glam::DVec3 as V;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MESH_ELEMENT_DERIVATION_VERSION: u32 = 1;
pub const MAX_BOUNDARY_VERTICES: usize = 256;
pub const MAX_RIDGE_POINTS: usize = 128;
const WORLD_LIMIT_M: f64 = 100_000.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeshSpec {
    /// Counter-clockwise or clockwise closed boundary polygon vertices [x, y, z] in metres;
    /// z is relative to owning story.
    pub boundary: Vec<[f64; 3]>,
    /// Solid skirt thickness below the lowest vertex elevation, in metres.
    pub skirt_depth_m: f64,
    /// Optional interior elevation points [x, y, z] inside the boundary; stored and
    /// validated, with nearest-boundary earcut/star triangulation when convex/simple.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interior_points: Vec<[f64; 3]>,
}

impl Default for MeshSpec {
    fn default() -> Self {
        Self {
            boundary: vec![[0., 0., 0.], [10., 0., 0.5], [10., 8., 1.2], [0., 8., 0.3]],
            skirt_depth_m: 1.0,
            interior_points: vec![],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshSnapshot {
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub surface_area_m2: f64,
    pub plan_area_m2: f64,
    pub material_volume_m3: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedMesh {
    pub identity: GeometryIdentity,
    pub geometry: MeshSnapshot,
}

fn signed_area_2d(pts: &[Point]) -> f64 {
    let mut sum = 0.;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    sum * 0.5
}

fn point_in_tri_2d(p: Point, a: Point, b: Point, c: Point) -> bool {
    let cross =
        |u: Point, v: Point, w: Point| (v.x - u.x) * (w.y - u.y) - (v.y - u.y) * (w.x - u.x);
    let c1 = cross(a, b, p);
    let c2 = cross(b, c, p);
    let c3 = cross(c, a, p);
    c1 >= -1e-9 && c2 >= -1e-9 && c3 >= -1e-9
}

impl MeshSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot(0.).map(|_| ())
    }

    pub fn snapshot(&self, story_elevation: f64) -> Result<MeshSnapshot, String> {
        if !story_elevation.is_finite()
            || !(3..=MAX_BOUNDARY_VERTICES).contains(&self.boundary.len())
            || self.interior_points.len() > MAX_RIDGE_POINTS
            || !self.skirt_depth_m.is_finite()
            || !(0.05..=200.).contains(&self.skirt_depth_m)
        {
            return Err(
                "Mesh boundary requires 3..256 vertices and skirt_depth_m in 0.05..200m".into(),
            );
        }
        for p in self.boundary.iter().chain(&self.interior_points) {
            if p.iter().any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M) {
                return Err("Mesh vertices must be finite within model limits".into());
            }
        }
        let mut boundary = self.boundary.clone();
        let mut outline: Vec<Point> = boundary.iter().map(|p| Point::new(p[0], p[1])).collect();
        let area = signed_area_2d(&outline);
        if area.abs() < 1e-4 {
            return Err("Mesh boundary polygon has degenerate area".into());
        }
        if area < 0. {
            boundary.reverse();
            outline.reverse();
        }
        // Reject self-intersecting boundary edges.
        let n = outline.len();
        for i in 0..n {
            let a1 = outline[i];
            let a2 = outline[(i + 1) % n];
            if a1.distance(a2) < 1e-4 {
                return Err("Mesh boundary contains coincident adjacent vertices".into());
            }
            for j in (i + 2)..n {
                if i == 0 && j + 1 == n {
                    continue;
                }
                let b1 = outline[j];
                let b2 = outline[(j + 1) % n];
                if crate::geometry::segments_intersect(a1, a2, b1, b2) {
                    return Err("Mesh boundary polygon must not self-intersect".into());
                }
            }
        }
        for pt in &self.interior_points {
            let p2 = Point::new(pt[0], pt[1]);
            if !crate::geometry::contains(p2, &outline) {
                return Err(
                    "Mesh interior elevation point must lie strictly inside boundary".into(),
                );
            }
        }

        // Base elevation below lowest point (boundary + interior).
        let min_rel_z = boundary
            .iter()
            .chain(&self.interior_points)
            .map(|p| p[2])
            .fold(f64::INFINITY, f64::min);
        let base_z = story_elevation + min_rel_z - self.skirt_depth_m;
        if !base_z.is_finite() || base_z.abs() >= WORLD_LIMIT_M {
            return Err("Mesh base elevation exceeds model limits".into());
        }

        // Triangulate 2D outline via geo earcut (mapping vertices back to 3D with exact z).
        let base_tris_2d = crate::geometry::triangulate_polygon(&outline);
        if base_tris_2d.is_empty() {
            return Err("Failed to triangulate Mesh boundary".into());
        }
        let lookup_z = |p: Point| -> f64 {
            boundary
                .iter()
                .min_by(|a, b| {
                    Point::new(a[0], a[1])
                        .distance(p)
                        .total_cmp(&Point::new(b[0], b[1]).distance(p))
                })
                .map(|v| story_elevation + v[2])
                .unwrap_or(story_elevation)
        };
        let mut top_tris: Vec<[V; 3]> = base_tris_2d
            .iter()
            .map(|&[a, b, c]| {
                let va = V::new(a.x, a.y, lookup_z(a));
                let vb = V::new(b.x, b.y, lookup_z(b));
                let vc = V::new(c.x, c.y, lookup_z(c));
                if (vb.x - va.x) * (vc.y - va.y) - (vb.y - va.y) * (vc.x - va.x) >= 0. {
                    [va, vb, vc]
                } else {
                    [va, vc, vb]
                }
            })
            .collect();

        // Insert optional interior points while preserving a watertight 2-manifold mesh
        // (either strictly inside one triangle -> 1-to-3 split, or on a shared interior
        // edge -> split both adjacent triangles 2-to-4 with zero T-junctions).
        for ip in &self.interior_points {
            let vp = V::new(ip[0], ip[1], story_elevation + ip[2]);
            let p2 = Point::new(ip[0], ip[1]);
            // Reject duplicate of any existing vertex
            if top_tris
                .iter()
                .any(|t| t.iter().any(|v| (v.x - p2.x).hypot(v.y - p2.y) < 1e-4))
            {
                return Err("Mesh interior point duplicates an existing vertex".into());
            }
            // Reject points lying on any boundary edge
            for i in 0..n {
                let a = outline[i];
                let b = outline[(i + 1) % n];
                if crate::geometry::segment_distance(p2, a, b) < 1e-4 {
                    return Err("Mesh interior point must lie strictly inside the boundary".into());
                }
            }
            let matching: Vec<usize> = top_tris
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    point_in_tri_2d(
                        p2,
                        Point::new(t[0].x, t[0].y),
                        Point::new(t[1].x, t[1].y),
                        Point::new(t[2].x, t[2].y),
                    )
                    .then_some(i)
                })
                .collect();
            if matching.is_empty() {
                return Err("Mesh interior point lies outside the boundary polygon".into());
            }
            let mut replacement = Vec::new();
            for &idx in matching.iter().rev() {
                let [a, b, c] = top_tris.remove(idx);
                for tri in [[a, b, vp], [b, c, vp], [c, a, vp]] {
                    let area2 = (tri[1].x - tri[0].x) * (tri[2].y - tri[0].y)
                        - (tri[1].y - tri[0].y) * (tri[2].x - tri[0].x);
                    if area2 > 1e-8 {
                        replacement.push(tri);
                    }
                }
            }
            top_tris.extend(replacement);
        }

        let mut triangles = Vec::with_capacity(top_tris.len() * 2 + n * 2);
        let mut edges = Vec::with_capacity(top_tris.len() * 3 + n * 3);
        let mut surface_area_m2 = 0.;
        for [a, b, c] in &top_tris {
            triangles.push([*a, *b, *c]);
            surface_area_m2 += 0.5 * (*b - *a).cross(*c - *a).length();
            edges.push([*a, *b]);
            edges.push([*b, *c]);
            edges.push([*c, *a]);
        }
        // Bottom cap (oriented downward -Z)
        for &[a, b, c] in &base_tris_2d {
            let va = V::new(a.x, a.y, base_z);
            let vb = V::new(b.x, b.y, base_z);
            let vc = V::new(c.x, c.y, base_z);
            if (vb.x - va.x) * (vc.y - va.y) - (vb.y - va.y) * (vc.x - va.x) >= 0. {
                triangles.push([va, vc, vb]);
            } else {
                triangles.push([va, vb, vc]);
            }
        }
        // Skirt side walls (CCW boundary => outward normal!)
        for i in 0..n {
            let j = (i + 1) % n;
            let t0 = V::new(
                boundary[i][0],
                boundary[i][1],
                story_elevation + boundary[i][2],
            );
            let t1 = V::new(
                boundary[j][0],
                boundary[j][1],
                story_elevation + boundary[j][2],
            );
            let b0 = V::new(boundary[i][0], boundary[i][1], base_z);
            let b1 = V::new(boundary[j][0], boundary[j][1], base_z);
            triangles.push([b0, b1, t1]);
            triangles.push([b0, t1, t0]);
            edges.push([b0, b1]);
            edges.push([b0, t0]);
        }

        let mesh = SurfaceMesh { triangles, edges };
        let metrics = crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
        Ok(MeshSnapshot {
            mesh,
            bounds: metrics.bounds,
            plan_paths: vec![outline],
            plan_triangles: base_tris_2d,
            surface_area_m2,
            plan_area_m2: area.abs(),
            material_volume_m3: metrics.signed_volume_m3.abs(),
        })
    }

    pub fn translate_unchecked(&mut self, offset: Point) {
        for p in self.boundary.iter_mut().chain(&mut self.interior_points) {
            p[0] += offset.x;
            p[1] += offset.y;
        }
    }

    pub fn transform(
        &mut self,
        origin: Point,
        angle_degrees: f64,
        scale: f64,
        mirror: bool,
        offset: Point,
    ) -> Result<(), String> {
        if !origin.finite()
            || !offset.finite()
            || !angle_degrees.is_finite()
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("Invalid Mesh transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let map = |p: [f64; 3]| {
            let x = (p[0] - origin.x) * scale * if mirror { -1. } else { 1. };
            let y = (p[1] - origin.y) * scale;
            [
                origin.x + x * cos - y * sin + offset.x,
                origin.y + x * sin + y * cos + offset.y,
                p[2] * scale,
            ]
        };
        let mut next = self.clone();
        next.boundary = self.boundary.iter().copied().map(map).collect();
        next.interior_points = self.interior_points.iter().copied().map(map).collect();
        next.skirt_depth_m *= scale;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

impl MeshSnapshot {
    pub fn ray_hit(&self, origin: V, direction: V) -> Option<f64> {
        let len = direction.length();
        if !origin.is_finite() || !direction.is_finite() || len <= 0. {
            return None;
        }
        let dir = direction / len;
        self.mesh
            .triangles
            .iter()
            .filter_map(|t| crate::geometry::ray_triangle(origin, dir, t[0], t[1], t[2]))
            .min_by(f64::total_cmp)
    }

    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        z_range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, String> {
        crate::geometry_validation::validate_clip_context(polygon, z_range)?;
        if polygon.is_none() && z_range.is_none() {
            return Ok(self.mesh.clone());
        }
        crate::cutaway_view::clip_closed_surface(&self.mesh, polygon, z_range)
    }
}

pub fn derive(project: &Project, element: &Element) -> Result<DerivedMesh, GeometryDiagnostic> {
    let Shape::Mesh { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_MESH",
            "shape",
            "Element is not a Mesh",
        ));
    };
    let elevation = project.elevation(element.story);
    let geometry = spec
        .snapshot(elevation)
        .map_err(|m| GeometryDiagnostic::error(element.id, "INVALID_MESH", "spec", m))?;
    let identity = crate::derived_geometry::identity(
        element.id,
        &element.shape,
        elevation,
        MESH_ELEMENT_DERIVATION_VERSION,
    )
    .map_err(|m| GeometryDiagnostic::error(element.id, "MESH_IDENTITY", "identity", m))?;
    Ok(DerivedMesh { identity, geometry })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_derives_watertight_terrain_solid_with_interior_peak_and_exact_volume() {
        let flat = MeshSpec {
            boundary: vec![[0., 0., 0.], [4., 0., 0.], [4., 5., 0.], [0., 5., 0.]],
            skirt_depth_m: 2.0,
            interior_points: vec![],
        };
        let snap = flat.snapshot(0.).unwrap();
        assert!((snap.plan_area_m2 - 20.).abs() < 1e-9);
        assert!((snap.material_volume_m3 - 40.).abs() < 1e-6);

        let peaked = MeshSpec {
            interior_points: vec![[2., 2.5, 3.0]],
            ..flat
        };
        let psnap = peaked.snapshot(0.).unwrap();
        assert!(psnap.material_volume_m3 > 40. + 1.);
        assert!(psnap.ray_hit(V::new(2., 2.5, 10.), V::NEG_Z).is_some());
        assert!(psnap.clipped(None, Some((-1.0, 1.5))).is_ok());

        let mut outside_pt = peaked;
        outside_pt.interior_points = vec![[10., 10., 1.]];
        assert!(outside_pt.validate().is_err());
    }
}

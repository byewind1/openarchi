//! Original indexed, single-shell closed triangle mesh. No implicit welding,
//! remeshing, orientation repair, convexification or second authoritative model.
use crate::{
    derived_geometry::{SurfaceMesh, inspect_closed_surface},
    model::Point,
};
use glam::DVec3 as V;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MORPH_DERIVATION_VERSION: u32 = 1;
pub const MAX_VERTICES: usize = 512;
pub const MAX_FACES: usize = 1024;
const WORLD_LIMIT_M: f64 = 100000.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MorphSpec {
    /// Project XY metres; Z metres relative to the owning story elevation.
    #[schemars(length(min = 4, max = 512))]
    pub vertices: Vec<[f64; 3]>,
    /// Zero-based vertex indices, consistently oriented outwards.
    #[schemars(length(min = 4, max = 1024))]
    pub faces: Vec<[u32; 3]>,
}

impl Default for MorphSpec {
    fn default() -> Self {
        // A tetrahedron is only an explicit authored default, not the mesh model.
        Self {
            vertices: vec![[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]],
            faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MorphSnapshot {
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub volume_m3: f64,
    pub surface_area_m2: f64,
    /// Actual projected triangles, including overlapping projections; no hull.
    pub plan_triangles: Vec<[Point; 3]>,
    /// Unique mesh edges projected into XY, not a fictitious single outline.
    pub plan_paths: Vec<Vec<Point>>,
    pub edit_nodes: Vec<V>,
    /// Numeric acceptance tolerance used for this mesh, not a formal proof.
    pub tolerance_m: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedMorph {
    pub identity: crate::derived_geometry::GeometryIdentity,
    pub geometry: MorphSnapshot,
}

pub fn derive(
    project: &crate::model::Project,
    element: &crate::model::Element,
) -> Result<DerivedMorph, crate::derived_geometry::GeometryDiagnostic> {
    use crate::derived_geometry::{self, GeometryDiagnostic};
    let crate::model::Shape::Morph { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_MORPH",
            "element",
            "Element is not a Morph",
        ));
    };
    if element.worksheet.is_some() || !project.stories.iter().any(|s| s.id == element.story) {
        return Err(GeometryDiagnostic::error(
            element.id,
            "INVALID_MORPH_SCOPE",
            "story",
            "Morph requires an existing architectural story, not a worksheet",
        ));
    }
    let elevation = project.elevation(element.story);
    let geometry = spec.snapshot(elevation).map_err(|message| {
        GeometryDiagnostic::error(element.id, "INVALID_MORPH", "parameters", message)
    })?;
    let identity = derived_geometry::identity(
        element.id,
        &(&element.shape, element.story, element.worksheet),
        elevation,
        MORPH_DERIVATION_VERSION,
    )
    .map_err(|message| {
        GeometryDiagnostic::error(element.id, "MORPH_INPUT_IDENTITY", "parameters", message)
    })?;
    Ok(DerivedMorph { identity, geometry })
}

impl MorphSnapshot {
    /// Nearest forward hit in physical metres, independent of direction magnitude.
    /// Invalid directions are errors, not a successful "no hit". Scale before
    /// normalizing to avoid overflow/underflow of the raw squared length.
    pub fn ray_hit(&self, origin: V, direction: V) -> Result<Option<f64>, String> {
        ray_hit_mesh(&self.mesh, origin, direction)
    }
}

/// Same physical-distance and error contract for a derived clipped mesh.
pub(crate) fn ray_hit_mesh(
    mesh: &SurfaceMesh,
    origin: V,
    direction: V,
) -> Result<Option<f64>, String> {
    let magnitude = direction.abs().max_element();
    if !origin.is_finite() || !direction.is_finite() || magnitude < 1e-150 {
        return Err("Morph ray requires finite origin/direction and max direction component at least 1e-150".into());
    }
    let scaled = direction / magnitude;
    let unit = scaled / scaled.length();
    let mut nearest: Option<f64> = None;
    for triangle in &mesh.triangles {
        if let Some(distance) = ray_triangle_m(origin, unit, *triangle)? {
            nearest = Some(nearest.map_or(distance, |old| old.min(distance)));
        }
    }
    Ok(nearest)
}

/// Scale triangle coordinates before Möller–Trumbore. The determinant threshold
/// is relative to the dimensionless triangle area, not a fixed area in metres²:
/// a valid 0.1 mm object must remain pickable. This is a floating-point geometric
/// query, not an exact-arithmetic intersection certificate.
fn ray_triangle_m(origin: V, unit: V, t: [V; 3]) -> Result<Option<f64>, String> {
    let e1 = t[1] - t[0];
    let e2 = t[2] - t[0];
    let scale = e1.abs().max(e2.abs()).max_element();
    if !scale.is_finite() || scale <= 0. {
        return Err("Morph ray encountered invalid derived triangle geometry".into());
    }
    let a = e1 / scale;
    let b = e2 / scale;
    let relative = (origin - t[0]) / scale;
    if !relative.is_finite() {
        return Err("Morph ray origin exceeds supported numerical range".into());
    }
    let normal_length = a.cross(b).length();
    if !normal_length.is_finite() || normal_length == 0. {
        return Err("Morph ray encountered a degenerate derived triangle".into());
    }
    let h = unit.cross(b);
    let determinant = a.dot(h);
    if determinant.abs() <= normal_length * (64. * f64::EPSILON) {
        return Ok(None);
    }
    let u = relative.dot(h) / determinant;
    let q = relative.cross(a);
    let v = unit.dot(q) / determinant;
    let distance = b.dot(q) / determinant * scale;
    if !u.is_finite() || !v.is_finite() || !distance.is_finite() {
        return Err("Morph ray intersection exceeds supported numerical range".into());
    }
    // Include a small dimensionless allowance at shared triangle boundaries;
    // this does not grow when the authored model is translated or resized.
    let barycentric_eps = 64. * f64::EPSILON;
    if u < -barycentric_eps || v < -barycentric_eps || u + v > 1. + barycentric_eps || distance < 0.
    {
        return Ok(None);
    }
    Ok(Some(distance))
}

fn valid(p: V) -> bool {
    p.is_finite() && p.abs().max_element() < WORLD_LIMIT_M
}
fn edge(a: u32, b: u32) -> (u32, u32) {
    if a < b { (a, b) } else { (b, a) }
}
fn distance_segment(p: V, a: V, b: V) -> f64 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_squared()).clamp(0., 1.);
    (p - (a + t * d)).length()
}
fn bounds(t: &[V; 3]) -> [V; 2] {
    [t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2])]
}
fn overlapping(a: [V; 2], b: [V; 2], eps: f64) -> bool {
    (a[0] - V::splat(eps)).cmple(b[1]).all() && (b[0] - V::splat(eps)).cmple(a[1]).all()
}
fn inside(p: V, t: [V; 3], n: V, eps: f64) -> bool {
    (0..3).all(|i| {
        let d = t[(i + 1) % 3] - t[i];
        d.cross(p - t[i]).dot(n) >= -eps * d.length()
    })
}

/// Contacts of two approximately coplanar segments, projected into their plane.
/// Ill-conditioned near-parallel contacts are conservatively treated as contact.
fn coplanar_edges(a: V, b: V, c: V, d: V, n: V, eps: f64, out: &mut Vec<V>) {
    let ab = b - a;
    let cd = d - c;
    let denom = ab.cross(cd).dot(n);
    let scale = ab.length().max(cd.length());
    if denom.abs() > eps * scale {
        let s = (c - a).cross(cd).dot(n) / denom;
        let t = (c - a).cross(ab).dot(n) / denom;
        if s >= -eps / ab.length()
            && s <= 1. + eps / ab.length()
            && t >= -eps / cd.length()
            && t <= 1. + eps / cd.length()
        {
            out.push(a + ab * s.clamp(0., 1.));
        }
    } else {
        for (p, x, y) in [(a, c, d), (b, c, d), (c, a, b), (d, a, b)] {
            if distance_segment(p, x, y) <= eps {
                out.push(p);
            }
        }
    }
}
fn edge_triangle(a: V, b: V, t: [V; 3], n: V, eps: f64, out: &mut Vec<V>) {
    let da = (a - t[0]).dot(n);
    let db = (b - t[0]).dot(n);
    if (da > eps && db > eps) || (da < -eps && db < -eps) {
        return;
    }
    if da.abs() <= eps && db.abs() <= eps {
        if inside(a, t, n, eps) {
            out.push(a);
        }
        if inside(b, t, n, eps) {
            out.push(b);
        }
        for i in 0..3 {
            coplanar_edges(a, b, t[i], t[(i + 1) % 3], n, eps, out);
        }
    } else {
        let ratio = (da / (da - db)).clamp(0., 1.);
        let p = if ratio == 0. {
            a
        } else if ratio == 1. {
            b
        } else {
            a + (b - a) * ratio
        };
        if inside(p, t, n, eps) {
            out.push(p);
        }
    }
}
fn illegal_intersection(a: [V; 3], b: [V; 3], shared: &[V], eps: f64) -> bool {
    if !overlapping(bounds(&a), bounds(&b), eps) {
        return false;
    }
    let na = (a[1] - a[0]).cross(a[2] - a[0]).normalize();
    let nb = (b[1] - b[0]).cross(b[2] - b[0]).normalize();
    // Strict plane separation is a cheap rejection even for overlapping AABBs.
    for (triangle, origin, normal) in [(a, b[0], nb), (b, a[0], na)] {
        let d = triangle.map(|p| (p - origin).dot(normal));
        if d.iter().all(|d| *d > eps) || d.iter().all(|d| *d < -eps) {
            return false;
        }
    }
    let mut contacts = Vec::new();
    for i in 0..3 {
        edge_triangle(a[i], a[(i + 1) % 3], b, nb, eps, &mut contacts);
        edge_triangle(b[i], b[(i + 1) % 3], a, na, eps, &mut contacts);
    }
    contacts.into_iter().any(|p| match shared {
        [] => true,
        [v] => p.distance(*v) > eps,
        [u, v] => distance_segment(p, *u, *v) > eps,
        _ => true,
    })
}

impl MorphSpec {
    /// Cheap structural admission only. Full topology/intersection validation
    /// belongs to snapshot(), once at the shared derived-geometry boundary.
    pub fn validate_input(&self) -> Result<(), String> {
        if !(4..=MAX_VERTICES).contains(&self.vertices.len())
            || !(4..=MAX_FACES).contains(&self.faces.len())
        {
            return Err("Morph requires 4..512 vertices and 4..1024 triangular faces".into());
        }
        if self.vertices.iter().any(|p| !valid(V::from_array(*p))) {
            return Err("Morph authored vertices exceed finite model bounds".into());
        }
        if self
            .faces
            .iter()
            .flatten()
            .any(|i| *i as usize >= self.vertices.len())
        {
            return Err("Morph face index is out of range".into());
        }
        Ok(())
    }

    /// Legacy scalar measure without expensive shell derivation. This is total
    /// authored triangle surface area, never plan union area or volume.
    pub fn surface_area_m2(&self) -> Result<f64, String> {
        self.validate_input()?;
        Ok(self
            .faces
            .iter()
            .map(|f| {
                let [a, b, c] = f.map(|i| V::from_array(self.vertices[i as usize]));
                (b - a).cross(c - a).length() * 0.5
            })
            .sum())
    }

    pub fn validate(&self) -> Result<(), String> {
        self.snapshot(0.).map(|_| ())
    }
    pub fn snapshot(&self, base_z: f64) -> Result<MorphSnapshot, String> {
        self.validate_input()?;
        if !base_z.is_finite() {
            return Err("Morph story elevation is not finite".into());
        }
        let local = self
            .vertices
            .iter()
            .copied()
            .map(V::from_array)
            .collect::<Vec<_>>();
        if local.iter().any(|p| !valid(*p)) {
            return Err("Morph authored vertices exceed finite model bounds".into());
        }
        let points = local
            .iter()
            .map(|p| *p + V::new(0., 0., base_z))
            .collect::<Vec<_>>();
        if points.iter().any(|p| !valid(*p)) {
            return Err("Morph world vertices exceed model bounds".into());
        }
        let lo = points.iter().copied().fold(V::splat(f64::INFINITY), V::min);
        let hi = points
            .iter()
            .copied()
            .fold(V::splat(f64::NEG_INFINITY), V::max);
        let eps = 1e-9_f64
            .max((hi - lo).max_element() * 1e-10)
            .max(lo.abs().max(hi.abs()).max_element() * 64. * f64::EPSILON);
        for i in 0..points.len() {
            for j in i + 1..points.len() {
                if points[i].distance(points[j]) <= eps * 16. {
                    return Err("Morph has duplicate or numerically indistinguishable vertices; welding is not implicit".into());
                }
            }
        }
        let mut used = vec![false; points.len()];
        let mut faces = BTreeSet::new();
        let mut edges = BTreeMap::<(u32, u32), Vec<(usize, bool)>>::new();
        let mut triangles = Vec::with_capacity(self.faces.len());
        let mut area = 0.;
        for (index, face) in self.faces.iter().enumerate() {
            if face.iter().any(|v| *v as usize >= points.len()) {
                return Err("Morph face index is out of range".into());
            }
            let mut canonical = *face;
            canonical.sort();
            if canonical[0] == canonical[1]
                || canonical[1] == canonical[2]
                || !faces.insert(canonical)
            {
                return Err("Morph has a duplicate face or repeated face index".into());
            }
            let t = face.map(|i| points[i as usize]);
            let normal = (t[1] - t[0]).cross(t[2] - t[0]);
            let max_edge = t[0]
                .distance(t[1])
                .max(t[1].distance(t[2]))
                .max(t[2].distance(t[0]));
            if normal.length() <= eps * 16. * max_edge {
                return Err("Morph triangle is degenerate or numerically too thin".into());
            }
            area += normal.length() * 0.5;
            triangles.push(t);
            for i in 0..3 {
                let a = face[i];
                let b = face[(i + 1) % 3];
                used[a as usize] = true;
                edges.entry(edge(a, b)).or_default().push((index, a < b));
            }
        }
        if used.iter().any(|v| !*v) {
            return Err("Morph has unused authored vertices".into());
        }
        if edges.values().any(|v| v.len() != 2 || v[0].1 == v[1].1) {
            return Err(
                "Morph must have exactly two oppositely oriented faces on every edge".into(),
            );
        }
        // Every vertex link must be one cycle, not two shells pinched at a point.
        for vertex in 0..points.len() as u32 {
            let mut link = BTreeMap::<u32, Vec<u32>>::new();
            for face in &self.faces {
                if let Some(i) = face.iter().position(|v| *v == vertex) {
                    let a = face[(i + 1) % 3];
                    let b = face[(i + 2) % 3];
                    link.entry(a).or_default().push(b);
                    link.entry(b).or_default().push(a);
                }
            }
            if link.values().any(|v| v.len() != 2) {
                return Err("Morph vertex neighbourhood is not manifold".into());
            }
            let mut seen = BTreeSet::new();
            let mut stack = vec![*link.keys().next().ok_or("Unused Morph vertex")?];
            while let Some(v) = stack.pop() {
                if seen.insert(v) {
                    stack.extend(link[&v].iter().copied());
                }
            }
            if seen.len() != link.len() {
                return Err("Morph vertex neighbourhood has disconnected fans".into());
            }
        }
        let metrics = inspect_closed_surface(&triangles)?;
        if metrics.component_count != 1 {
            return Err("Morph first version requires one connected closed shell; separate and nested shells refuse".into());
        }
        if metrics.signed_volume_m3 <= eps * area * 16. {
            return Err("Morph enclosed volume is numerically too small".into());
        }
        for i in 0..triangles.len() {
            for j in i + 1..triangles.len() {
                let shared = self.faces[i]
                    .iter()
                    .filter(|v| self.faces[j].contains(v))
                    .map(|v| points[*v as usize])
                    .collect::<Vec<_>>();
                if illegal_intersection(triangles[i], triangles[j], &shared, eps) {
                    return Err(format!(
                        "Morph faces {i} and {j} intersect or have unsupported non-topological contact"
                    ));
                }
            }
        }
        let mesh_edges = edges
            .keys()
            .map(|(a, b)| [points[*a as usize], points[*b as usize]])
            .collect::<Vec<_>>();
        let point2 = |p: V| Point::new(p.x, p.y);
        let plan_triangles = triangles
            .iter()
            .filter_map(|t| {
                let n = (t[1] - t[0]).cross(t[2] - t[0]);
                (n.z != 0.).then(|| t.map(point2))
            })
            .collect();
        let plan_paths = mesh_edges
            .iter()
            .filter(|[a, b]| a.x != b.x || a.y != b.y)
            .map(|e| e.iter().copied().map(point2).collect())
            .collect();
        Ok(MorphSnapshot {
            mesh: SurfaceMesh {
                triangles,
                edges: mesh_edges,
            },
            bounds: metrics.bounds,
            volume_m3: metrics.signed_volume_m3,
            surface_area_m2: area,
            plan_triangles,
            plan_paths,
            edit_nodes: points,
            tolerance_m: eps,
        })
    }

    pub fn translate_unchecked(&mut self, offset: Point) {
        for p in &mut self.vertices {
            p[0] += offset.x;
            p[1] += offset.y;
        }
    }
    /// Uniform 3D scale about origin=(x,y,0), project Z rotation, optional
    /// reflection in local X, then XY translation. Preserve outward orientation.
    pub fn transform(
        &mut self,
        origin: Point,
        angle_degrees: f64,
        scale: f64,
        mirror: bool,
        offset: Point,
    ) -> Result<(), String> {
        if !valid(V::new(origin.x, origin.y, 0.))
            || !valid(V::new(offset.x, offset.y, 0.))
            || !angle_degrees.is_finite()
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("Invalid Morph similarity transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let mut next = self.clone();
        for p in &mut next.vertices {
            let x = (p[0] - origin.x) * scale * if mirror { -1. } else { 1. };
            let y = (p[1] - origin.y) * scale;
            *p = [
                origin.x + x * cos - y * sin + offset.x,
                origin.y + x * sin + y * cos + offset.y,
                p[2] * scale,
            ];
        }
        if mirror {
            for face in &mut next.faces {
                face.swap(1, 2);
            }
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}

pub fn snapshot(spec: &MorphSpec, base_z: f64) -> Result<MorphSnapshot, String> {
    spec.snapshot(base_z)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-8, "{a} != {b}");
    }
    fn prism(outline: &[[f64; 2]], caps: &[[u32; 3]]) -> MorphSpec {
        let n = outline.len() as u32;
        let vertices = [0., 1.]
            .into_iter()
            .flat_map(|z| outline.iter().map(move |p| [p[0], p[1], z]))
            .collect();
        let mut faces = Vec::new();
        for &[a, b, c] in caps {
            faces.push([a, c, b]);
            faces.push([a + n, b + n, c + n]);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            faces.push([i, j, j + n]);
            faces.push([i, j + n, i + n]);
        }
        MorphSpec { vertices, faces }
    }
    fn cube() -> MorphSpec {
        prism(
            &[[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
            &[[0, 1, 2], [0, 2, 3]],
        )
    }

    #[test]
    fn tetrahedron_has_independent_volume_bounds_actual_mesh_and_story_elevation() {
        let spec = MorphSpec::default();
        let g = spec.snapshot(10.).unwrap();
        close(g.volume_m3, 4. / 3.);
        close(g.surface_area_m2, 6. + 2. * 3_f64.sqrt());
        assert_eq!(g.mesh.triangles.len(), 4);
        assert_eq!(g.mesh.edges.len(), 6);
        assert_eq!(g.bounds, [V::new(0., 0., 10.), V::new(2., 2., 12.)]);
        close(
            g.ray_hit(V::new(0.25, 0.25, 15.), -V::Z).unwrap().unwrap(),
            3.5,
        );
        assert_eq!(g.ray_hit(V::new(1.8, 1.8, 15.), -V::Z).unwrap(), None);
        assert_eq!(spec.vertices[0], [0., 0., 0.]);
        let wire = serde_json::to_value(&spec).unwrap();
        assert!(wire.get("mesh").is_none());
        assert_eq!(serde_json::from_value::<MorphSpec>(wire).unwrap(), spec);
    }

    #[test]
    fn concave_closed_shell_keeps_projection_and_ray_void_outside_its_hull() {
        let spec = prism(
            &[[0., 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]],
            &[[0, 1, 3], [1, 2, 3], [0, 3, 5], [3, 4, 5]],
        );
        let g = spec.snapshot(0.).unwrap();
        close(g.volume_m3, 3.);
        close(g.surface_area_m2, 14.);
        assert_eq!(g.bounds, [V::ZERO, V::new(2., 2., 1.)]);
        close(g.ray_hit(V::new(0.5, 1.5, 2.), -V::Z).unwrap().unwrap(), 1.);
        assert_eq!(g.ray_hit(V::new(1.5, 1.5, 2.), -V::Z).unwrap(), None);
        let hole = [
            Point::new(1.4, 1.4),
            Point::new(1.6, 1.4),
            Point::new(1.6, 1.6),
            Point::new(1.4, 1.6),
        ];
        assert!(!crate::geometry::triangles_intersect_polygon(
            &g.plan_triangles,
            &hole
        ));
        let material = [
            Point::new(0.4, 1.4),
            Point::new(0.6, 1.4),
            Point::new(0.6, 1.6),
            Point::new(0.4, 1.6),
        ];
        assert!(crate::geometry::triangles_intersect_polygon(
            &g.plan_triangles,
            &material
        ));
    }

    #[test]
    fn incomplete_inconsistent_duplicate_and_nonmanifold_topology_refuses() {
        let original = cube();
        let mut bad = original.clone();
        bad.faces.pop();
        assert!(bad.validate().is_err());
        let mut bad = original.clone();
        bad.faces[0].swap(1, 2);
        assert!(bad.validate().is_err());
        let mut bad = original.clone();
        bad.faces.push(bad.faces[0]);
        assert!(bad.validate().is_err());
        let mut bad = original.clone();
        bad.faces[0][0] = 99;
        assert!(bad.validate().is_err());
        let mut bad = original.clone();
        bad.vertices[1] = bad.vertices[0];
        assert!(bad.validate().is_err());
        let mut bad = original.clone();
        bad.vertices.push([3., 3., 3.]);
        assert!(bad.validate().is_err());
        let mut bad = original.clone();
        for f in &mut bad.faces {
            f.swap(1, 2);
        }
        assert!(bad.validate().is_err());
        let mut pinched = MorphSpec::default();
        pinched
            .vertices
            .extend([[-2., 0., 0.], [0., -2., 0.], [0., 0., -2.]]);
        for face in MorphSpec::default().faces {
            let mut f = face.map(|v| if v == 0 { 0 } else { v + 3 });
            f.swap(1, 2);
            pinched.faces.push(f);
        }
        assert!(
            pinched
                .validate()
                .unwrap_err()
                .contains("disconnected fans")
        );
        let mut disjoint = original.clone();
        disjoint
            .vertices
            .extend(original.vertices.iter().map(|p| [p[0] + 5., p[1], p[2]]));
        disjoint
            .faces
            .extend(original.faces.iter().map(|f| f.map(|v| v + 8)));
        assert!(
            disjoint
                .validate()
                .unwrap_err()
                .contains("one connected closed shell")
        );
    }

    #[test]
    fn tiny_valid_tetrahedron_is_pickable_with_physical_distance() {
        let mut spec = MorphSpec::default();
        for point in &mut spec.vertices {
            for coordinate in point {
                *coordinate *= 0.00005;
            }
        }
        let geometry = spec.snapshot(0.).unwrap();
        let origin = V::new(0.00002, 0.00002, 0.001);
        let expected = 0.00094;
        for factor in [1e-100, 0.25, 1., 7., 1e300] {
            let distance = geometry.ray_hit(origin, -V::Z * factor).unwrap().unwrap();
            assert!((distance - expected).abs() < 1e-14, "{distance}");
        }
        assert_eq!(
            geometry
                .ray_hit(V::new(0.00008, 0.00008, 0.001), -V::Z)
                .unwrap(),
            None
        );
        assert_eq!(geometry.ray_hit(origin, V::Z).unwrap(), None);
    }

    #[test]
    fn ray_distance_is_direction_scale_invariant_and_invalid_is_not_a_miss() {
        let geometry = cube().snapshot(0.).unwrap();
        let origin = V::new(0.5, 0.5, 3.);
        for factor in [1e-100, 1., 7., 1e300] {
            close(
                geometry.ray_hit(origin, -V::Z * factor).unwrap().unwrap(),
                2.,
            );
        }
        // From inside the material, return the next boundary in front.
        close(
            geometry
                .ray_hit(V::new(0.5, 0.5, 0.5), V::X * 7.)
                .unwrap()
                .unwrap(),
            0.5,
        );
        for direction in [
            V::ZERO,
            V::Z * 1e-300,
            V::splat(f64::NAN),
            V::splat(f64::INFINITY),
        ] {
            assert!(geometry.ray_hit(origin, direction).is_err());
        }
        assert!(geometry.ray_hit(V::splat(f64::INFINITY), -V::Z).is_err());
    }

    #[test]
    fn genus_one_torus_keeps_its_through_hole_and_polyhedral_volume() {
        // Polygonal torus: 12 sectors around the main radius R=3 and 8
        // vertices around the tube radius r=1. This is a single closed
        // connected 2-manifold, but is not simply connected (genus one).
        let (sectors, tube) = (12_u32, 8_u32);
        let mut spec = MorphSpec {
            vertices: Vec::new(),
            faces: Vec::new(),
        };
        for i in 0..sectors {
            let u = std::f64::consts::TAU * f64::from(i) / f64::from(sectors);
            for j in 0..tube {
                let v = std::f64::consts::TAU * f64::from(j) / f64::from(tube);
                spec.vertices
                    .push([(3. + v.cos()) * u.cos(), (3. + v.cos()) * u.sin(), v.sin()]);
            }
        }
        for i in 0..sectors {
            for j in 0..tube {
                let a = i * tube + j;
                let b = ((i + 1) % sectors) * tube + j;
                let c = ((i + 1) % sectors) * tube + (j + 1) % tube;
                let d = i * tube + (j + 1) % tube;
                spec.faces.extend([[a, b, c], [a, c, d]]);
            }
        }
        let g = spec.snapshot(0.).unwrap();
        assert_eq!(spec.vertices.len(), 96);
        assert_eq!(g.mesh.edges.len(), 288);
        assert_eq!(spec.faces.len(), 192);
        assert_eq!(
            spec.vertices.len() + spec.faces.len(),
            g.mesh.edges.len(),
            "Euler characteristic zero for genus one"
        );
        // Polygonal solid, not the smooth-torus formula 2*pi²*R*r².
        // N*M/2 * R*r² * sin(2*pi/N) * sin(2*pi/M) = 36*sqrt(2).
        close(g.volume_m3, 36. * 2_f64.sqrt());
        assert_eq!(g.ray_hit(V::new(0., 0., 3.), -V::Z).unwrap(), None);
        close(
            g.ray_hit(V::new(3.2, 0., 3.), -V::Z).unwrap().unwrap(),
            2. + 0.2 * (2_f64.sqrt() - 1.),
        );
        let hole = [
            Point::new(-0.2, -0.2),
            Point::new(0.2, -0.2),
            Point::new(0.2, 0.2),
            Point::new(-0.2, 0.2),
        ];
        assert!(!crate::geometry::triangles_intersect_polygon(
            &g.plan_triangles,
            &hole
        ));
    }

    #[test]
    fn self_intersection_and_non_topological_coplanar_contacts_refuse() {
        let mut crossed = cube();
        crossed.vertices[4] = [0.4, 0.4, -0.5];
        assert!(
            crossed.validate().is_err(),
            "Closed edge counts alone must not accept a folded-through face"
        );
        let a = [V::new(0., 0., 0.), V::new(2., 0., 0.), V::new(0., 2., 0.)];
        let overlap = [
            V::new(0.25, 0.25, 0.),
            V::new(1.5, 0.25, 0.),
            V::new(0.25, 1.5, 0.),
        ];
        assert!(illegal_intersection(a, overlap, &[], 1e-9));
        let crossing = [
            V::new(0.5, 0.5, -1.),
            V::new(0.5, 0.5, 1.),
            V::new(1.5, 0.5, 0.),
        ];
        assert!(illegal_intersection(a, crossing, &[], 1e-9));
        let adjacent = [V::new(2., 0., 0.), V::new(0., 0., 0.), V::new(0., -2., 0.)];
        assert!(!illegal_intersection(a, adjacent, &[a[0], a[1]], 1e-9));
        let folded = [a[1], a[0], V::new(0.2, 0.2, 0.)];
        assert!(illegal_intersection(a, folded, &[a[0], a[1]], 1e-9));
        let vertex_only = [a[0], V::new(-1., 0., 1.), V::new(0., -1., 1.)];
        assert!(!illegal_intersection(a, vertex_only, &[a[0]], 1e-9));
    }

    #[test]
    fn transformed_mesh_preserves_outward_volume_and_validation_is_atomic() {
        let mut spec = cube();
        spec.transform(Point::default(), 90., 2., true, Point::new(90000., 80000.))
            .unwrap();
        let g = spec.snapshot(0.).unwrap();
        close(g.volume_m3, 8.);
        close(g.bounds[0].x, 89998.);
        close(g.bounds[1].x, 90000.);
        close(g.bounds[0].y, 79998.);
        close(g.bounds[1].y, 80000.);
        let before = spec.clone();
        assert!(
            spec.transform(Point::default(), 0., 0., false, Point::default())
                .is_err()
        );
        assert_eq!(spec, before);
        assert!(spec.snapshot(100000.).is_err());
        let mut bad = cube();
        bad.vertices[0][0] = f64::NAN;
        assert!(bad.validate().is_err());
        let mut bad = cube();
        bad.vertices[0][0] = 100000.;
        assert!(bad.validate().is_err());
        let mut bad = cube();
        bad.vertices.resize(MAX_VERTICES + 1, [0.; 3]);
        assert!(bad.validate().is_err());
        let mut wire = serde_json::to_value(cube()).unwrap();
        wire["repair"] = serde_json::json!(true);
        assert!(serde_json::from_value::<MorphSpec>(wire).is_err());
    }
}

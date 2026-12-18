//! Original structural Shell element (Extruded arch/folded shell & Revolved vault/dome shell).
//! Produces a watertight thickened manifold solid with real volume and surface area.
use crate::{
    derived_geometry::{GeometryDiagnostic, GeometryIdentity, SurfaceMesh},
    model::{Element, Point, Project, Shape},
};
use glam::DVec3 as V;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const SHELL_DERIVATION_VERSION: u32 = 1;
pub const MAX_PROFILE_POINTS: usize = 64;
const WORLD_LIMIT_M: f64 = 100_000.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShellGeometry {
    /// Open 2D profile [x, z] offset in-plane by thickness_m and extruded along local +Y.
    Extruded {
        profile: Vec<[f64; 2]>,
        extrusion_length_m: f64,
    },
    /// Open 2D profile [radius_m, z_m] (radius > 0) revolved around local Z axis.
    Revolved {
        profile: Vec<[f64; 2]>,
        start_angle_degrees: f64,
        sweep_degrees: f64,
        #[schemars(range(min = 4, max = 64))]
        segments: u16,
    },
}

impl Default for ShellGeometry {
    fn default() -> Self {
        // Simple barrel-vault arch profile spanning 6m, height 2.5m.
        let mut profile = Vec::new();
        let segs = 8;
        for i in 0..=segs {
            let a = std::f64::consts::PI * (1. - i as f64 / segs as f64);
            profile.push([3.0 * a.cos(), 2.5 * a.sin()]);
        }
        Self::Extruded {
            profile,
            extrusion_length_m: 8.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShellSpec {
    /// Local origin [x, y, z] in project metres (z relative to owning story).
    pub origin: [f64; 3],
    pub rotation_degrees: f64,
    pub thickness_m: f64,
    pub geometry: ShellGeometry,
}

impl Default for ShellSpec {
    fn default() -> Self {
        Self {
            origin: [0., 0., 2.0],
            rotation_degrees: 0.,
            thickness_m: 0.18,
            geometry: ShellGeometry::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShellSnapshot {
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub surface_area_m2: f64,
    pub material_volume_m3: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedShell {
    pub identity: GeometryIdentity,
    pub geometry: ShellSnapshot,
}

/// Build an offset closed 2D loop from an open polyline `pts` with thickness `t` (positive left normal).
fn thicken_profile_2d(pts: &[[f64; 2]], t: f64) -> Result<(Vec<[f64; 2]>, Vec<[f64; 2]>), String> {
    if !(2..=MAX_PROFILE_POINTS).contains(&pts.len()) {
        return Err("Shell profile requires 2..64 points".into());
    }
    let mut normals = Vec::with_capacity(pts.len() - 1);
    for w in pts.windows(2) {
        let dx = w[1][0] - w[0][0];
        let dz = w[1][1] - w[0][1];
        let len = dx.hypot(dz);
        if !len.is_finite() || len < 1e-3 {
            return Err("Shell profile contains degenerate segment".into());
        }
        // Left normal in (x, z) plane: (-dz/len, dx/len)
        normals.push([-dz / len, dx / len]);
    }
    let mut top = Vec::with_capacity(pts.len());
    for i in 0..pts.len() {
        let n = if i == 0 {
            normals[0]
        } else if i + 1 == pts.len() {
            normals[normals.len() - 1]
        } else {
            let sx = normals[i - 1][0] + normals[i][0];
            let sz = normals[i - 1][1] + normals[i][1];
            let sl = sx.hypot(sz);
            if sl < 1e-4 {
                normals[i]
            } else {
                [sx / sl, sz / sl]
            }
        };
        top.push([pts[i][0] + n[0] * t, pts[i][1] + n[1] * t]);
    }
    Ok((pts.to_vec(), top))
}

fn push_quad(triangles: &mut Vec<[V; 3]>, a: V, b: V, c: V, d: V) {
    triangles.push([a, b, c]);
    triangles.push([a, c, d]);
}

impl ShellSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot(0.).map(|_| ())
    }

    pub fn snapshot(&self, story_elevation: f64) -> Result<ShellSnapshot, String> {
        if !story_elevation.is_finite()
            || self
                .origin
                .iter()
                .any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M)
            || !self.rotation_degrees.is_finite()
            || !self.thickness_m.is_finite()
            || !(0.02..=5.).contains(&self.thickness_m)
        {
            return Err("Shell origin, rotation or thickness is invalid".into());
        }
        let (sin, cos) = self
            .rotation_degrees
            .rem_euclid(360.)
            .to_radians()
            .sin_cos();
        let origin = V::new(
            self.origin[0],
            self.origin[1],
            story_elevation + self.origin[2],
        );
        let to_world = |lx: f64, ly: f64, lz: f64| {
            origin + V::new(lx * cos - ly * sin, lx * sin + ly * cos, lz)
        };

        let mut triangles = Vec::new();
        let mut edges = Vec::new();
        let mut plan_paths = Vec::new();
        let mut plan_triangles = Vec::new();

        match &self.geometry {
            ShellGeometry::Extruded {
                profile,
                extrusion_length_m,
            } => {
                if !extrusion_length_m.is_finite() || !(0.05..=200.).contains(extrusion_length_m) {
                    return Err("Shell extrusion_length_m must be 0.05..200m".into());
                }
                if profile.iter().any(|p| {
                    !p[0].is_finite() || !p[1].is_finite() || p[0].abs() > 500. || p[1].abs() > 500.
                }) {
                    return Err("Shell profile points must be finite within 500m".into());
                }
                let (bot, top) = thicken_profile_2d(profile, self.thickness_m)?;
                let m = bot.len();
                let len = *extrusion_length_m;
                // Build closed prism along local +Y using segment strips so orientation is always outward.
                let mut rings_front_b = Vec::with_capacity(m);
                let mut rings_front_t = Vec::with_capacity(m);
                let mut rings_back_b = Vec::with_capacity(m);
                let mut rings_back_t = Vec::with_capacity(m);
                for i in 0..m {
                    rings_front_b.push(to_world(bot[i][0], 0., bot[i][1]));
                    rings_front_t.push(to_world(top[i][0], 0., top[i][1]));
                    rings_back_b.push(to_world(bot[i][0], len, bot[i][1]));
                    rings_back_t.push(to_world(top[i][0], len, top[i][1]));
                }
                // Check cross-section orientation in XZ plane (with normal along +Y); ensure positive volume.
                for i in 0..(m - 1) {
                    // Top skin
                    push_quad(
                        &mut triangles,
                        rings_front_t[i],
                        rings_back_t[i],
                        rings_back_t[i + 1],
                        rings_front_t[i + 1],
                    );
                    // Bottom skin
                    push_quad(
                        &mut triangles,
                        rings_front_b[i],
                        rings_front_b[i + 1],
                        rings_back_b[i + 1],
                        rings_back_b[i],
                    );
                    // Front end cap (y=0)
                    push_quad(
                        &mut triangles,
                        rings_front_b[i],
                        rings_front_t[i],
                        rings_front_t[i + 1],
                        rings_front_b[i + 1],
                    );
                    // Back end cap (y=len)
                    push_quad(
                        &mut triangles,
                        rings_back_b[i],
                        rings_back_b[i + 1],
                        rings_back_t[i + 1],
                        rings_back_t[i],
                    );
                    edges.push([rings_front_t[i], rings_front_t[i + 1]]);
                    edges.push([rings_back_t[i], rings_back_t[i + 1]]);
                    edges.push([rings_front_b[i], rings_front_b[i + 1]]);
                    edges.push([rings_back_b[i], rings_back_b[i + 1]]);
                }
                // Start & end thickness edge caps
                push_quad(
                    &mut triangles,
                    rings_front_b[0],
                    rings_back_b[0],
                    rings_back_t[0],
                    rings_front_t[0],
                );
                push_quad(
                    &mut triangles,
                    rings_front_b[m - 1],
                    rings_front_t[m - 1],
                    rings_back_t[m - 1],
                    rings_back_b[m - 1],
                );
                edges.push([rings_front_t[0], rings_back_t[0]]);
                edges.push([rings_front_t[m - 1], rings_back_t[m - 1]]);

                // Plan footprint rectangle covering profile X span along extrusion length.
                let min_x = bot
                    .iter()
                    .chain(&top)
                    .map(|p| p[0])
                    .fold(f64::INFINITY, f64::min);
                let max_x = bot
                    .iter()
                    .chain(&top)
                    .map(|p| p[0])
                    .fold(f64::NEG_INFINITY, f64::max);
                let rect = vec![
                    Point::new(to_world(min_x, 0., 0.).x, to_world(min_x, 0., 0.).y),
                    Point::new(to_world(max_x, 0., 0.).x, to_world(max_x, 0., 0.).y),
                    Point::new(to_world(max_x, len, 0.).x, to_world(max_x, len, 0.).y),
                    Point::new(to_world(min_x, len, 0.).x, to_world(min_x, len, 0.).y),
                ];
                plan_triangles.extend(crate::geometry::triangulate_polygon(&rect));
                plan_paths.push(rect);
            }
            ShellGeometry::Revolved {
                profile,
                start_angle_degrees,
                sweep_degrees,
                segments,
            } => {
                if !start_angle_degrees.is_finite()
                    || !sweep_degrees.is_finite()
                    || !(15. ..=360.).contains(sweep_degrees)
                    || !(4..=64).contains(segments)
                {
                    return Err(
                        "Revolved shell requires sweep_degrees in 15..360 and 4..64 segments"
                            .into(),
                    );
                }
                if profile.iter().any(|p| {
                    !p[0].is_finite()
                        || !p[1].is_finite()
                        || p[0] <= 0.05
                        || p[0] > 500.
                        || p[1].abs() > 500.
                }) {
                    return Err("Revolved shell profile radii must be 0.05..500m".into());
                }
                let (inner, outer) = thicken_profile_2d(profile, self.thickness_m)?;
                if outer.iter().any(|p| p[0] <= 0.01) {
                    return Err("Revolved shell thickness crosses revolution axis".into());
                }
                let m = inner.len();
                let segs = usize::from(*segments);
                let full_circle = (*sweep_degrees - 360.).abs() < 1e-6;
                let ring_count = if full_circle { segs } else { segs + 1 };
                let mut in_rings: Vec<Vec<V>> = Vec::with_capacity(ring_count);
                let mut out_rings: Vec<Vec<V>> = Vec::with_capacity(ring_count);
                for s in 0..ring_count {
                    let a = (start_angle_degrees + *sweep_degrees * (s as f64) / (segs as f64))
                        .to_radians();
                    let (sa, ca) = a.sin_cos();
                    in_rings.push(
                        inner
                            .iter()
                            .map(|&[r, z]| to_world(r * ca, r * sa, z))
                            .collect(),
                    );
                    out_rings.push(
                        outer
                            .iter()
                            .map(|&[r, z]| to_world(r * ca, r * sa, z))
                            .collect(),
                    );
                }
                for s in 0..segs {
                    let next = if full_circle { (s + 1) % segs } else { s + 1 };
                    for i in 0..(m - 1) {
                        push_quad(
                            &mut triangles,
                            out_rings[s][i],
                            out_rings[next][i],
                            out_rings[next][i + 1],
                            out_rings[s][i + 1],
                        );
                        push_quad(
                            &mut triangles,
                            in_rings[s][i],
                            in_rings[s][i + 1],
                            in_rings[next][i + 1],
                            in_rings[next][i],
                        );
                        edges.push([out_rings[s][i], out_rings[next][i]]);
                    }
                    // Bottom & top profile end ribbons
                    push_quad(
                        &mut triangles,
                        in_rings[s][0],
                        in_rings[next][0],
                        out_rings[next][0],
                        out_rings[s][0],
                    );
                    push_quad(
                        &mut triangles,
                        in_rings[s][m - 1],
                        out_rings[s][m - 1],
                        out_rings[next][m - 1],
                        in_rings[next][m - 1],
                    );
                }
                if !full_circle {
                    for i in 0..(m - 1) {
                        push_quad(
                            &mut triangles,
                            in_rings[0][i],
                            out_rings[0][i],
                            out_rings[0][i + 1],
                            in_rings[0][i + 1],
                        );
                        push_quad(
                            &mut triangles,
                            in_rings[segs][i],
                            in_rings[segs][i + 1],
                            out_rings[segs][i + 1],
                            out_rings[segs][i],
                        );
                    }
                }
                // Plan footprint ring from outermost radius.
                let max_r = inner
                    .iter()
                    .chain(&outer)
                    .map(|p| p[0])
                    .fold(0.0_f64, f64::max);
                let mut ring = Vec::with_capacity(segs + 2);
                for s in 0..ring_count {
                    let a = (start_angle_degrees + *sweep_degrees * (s as f64) / (segs as f64))
                        .to_radians();
                    let w = to_world(max_r * a.cos(), max_r * a.sin(), 0.);
                    ring.push(Point::new(w.x, w.y));
                }
                if !full_circle {
                    ring.push(Point::new(origin.x, origin.y));
                }
                plan_triangles.extend(crate::geometry::triangulate_polygon(&ring));
                plan_paths.push(ring);
            }
        }

        // Guarantee positive outward orientation via signed volume check.
        let mut signed_vol6 = 0.;
        for &[a, b, c] in &triangles {
            signed_vol6 += a.dot(b.cross(c));
        }
        if signed_vol6 < 0. {
            for t in &mut triangles {
                t.swap(1, 2);
            }
        }
        let mesh = SurfaceMesh { triangles, edges };
        let metrics = crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
        let surface_area_m2 = mesh
            .triangles
            .iter()
            .map(|&[a, b, c]| 0.5 * (b - a).cross(c - a).length())
            .sum();
        Ok(ShellSnapshot {
            mesh,
            bounds: metrics.bounds,
            plan_paths,
            plan_triangles,
            surface_area_m2,
            material_volume_m3: metrics.signed_volume_m3.abs(),
        })
    }

    pub fn translate_unchecked(&mut self, offset: Point) {
        self.origin[0] += offset.x;
        self.origin[1] += offset.y;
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
            return Err("Invalid Shell transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let x = (self.origin[0] - origin.x) * scale * if mirror { -1. } else { 1. };
        let y = (self.origin[1] - origin.y) * scale;
        let mut next = self.clone();
        next.origin = [
            origin.x + x * cos - y * sin + offset.x,
            origin.y + x * sin + y * cos + offset.y,
            self.origin[2] * scale,
        ];
        next.rotation_degrees = (if mirror {
            180. - self.rotation_degrees
        } else {
            self.rotation_degrees
        } + angle_degrees)
            .rem_euclid(360.);
        next.thickness_m *= scale;
        match &mut next.geometry {
            ShellGeometry::Extruded {
                profile,
                extrusion_length_m,
            } => {
                for p in profile {
                    p[0] *= scale;
                    p[1] *= scale;
                }
                *extrusion_length_m *= scale;
            }
            ShellGeometry::Revolved { profile, .. } => {
                for p in profile {
                    p[0] *= scale;
                    p[1] *= scale;
                }
            }
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}

impl ShellSnapshot {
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

pub fn derive(project: &Project, element: &Element) -> Result<DerivedShell, GeometryDiagnostic> {
    let Shape::Shell { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_SHELL",
            "shape",
            "Element is not a Shell",
        ));
    };
    let elevation = project.elevation(element.story);
    let geometry = spec
        .snapshot(elevation)
        .map_err(|m| GeometryDiagnostic::error(element.id, "INVALID_SHELL", "spec", m))?;
    let identity = crate::derived_geometry::identity(
        element.id,
        &element.shape,
        elevation,
        SHELL_DERIVATION_VERSION,
    )
    .map_err(|m| GeometryDiagnostic::error(element.id, "SHELL_IDENTITY", "identity", m))?;
    Ok(DerivedShell { identity, geometry })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extruded_and_revolved_shells_derive_watertight_solids_and_clip() {
        let ext = ShellSpec::default();
        let esnap = ext.snapshot(0.).unwrap();
        assert!(esnap.material_volume_m3 > 5.0);
        assert!(esnap.ray_hit(V::new(0., 4., 10.), V::NEG_Z).is_some());
        assert!(esnap.clipped(None, Some((2.5, 4.0))).is_ok());

        let rev = ShellSpec {
            origin: [0., 0., 0.],
            rotation_degrees: 0.,
            thickness_m: 0.15,
            geometry: ShellGeometry::Revolved {
                profile: vec![[3.0, 0.0], [2.2, 1.8], [0.6, 2.8]],
                start_angle_degrees: 0.,
                sweep_degrees: 180.,
                segments: 16,
            },
        };
        let rsnap = rev.snapshot(0.).unwrap();
        assert!(rsnap.material_volume_m3 > 1.0);
        assert!(rsnap.clipped(None, Some((0.5, 2.5))).is_ok());

        let mut bad = ext;
        bad.thickness_m = 0.;
        assert!(bad.validate().is_err());
    }
}

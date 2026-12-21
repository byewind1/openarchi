//! Original generic architectural/structural Void Opening (distinct from Door/Window).
//! Represents a selectable 3D void prism/cylinder with real void volume and optional host reference.
use crate::{
    derived_geometry::{GeometryDiagnostic, GeometryIdentity, SurfaceMesh},
    model::{Element, Point, Project, Shape},
};
use glam::DVec3 as V;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const VOID_OPENING_DERIVATION_VERSION: u32 = 1;
const WORLD_LIMIT_M: f64 = 100_000.;
pub const MIN_DIM_M: f64 = 0.02;
pub const MAX_DIM_M: f64 = 50.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VoidOrientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VoidProfile {
    Rectangular {
        width_m: f64,
        height_m: f64,
    },
    Circular {
        diameter_m: f64,
        #[schemars(range(min = 8, max = 64))]
        segments: u16,
    },
}

impl Default for VoidProfile {
    fn default() -> Self {
        Self::Rectangular {
            width_m: 0.8,
            height_m: 0.8,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoidOpeningSpec {
    /// Center position [x, y, z] in project XY metres; z is relative to owning story.
    pub position: [f64; 3],
    pub rotation_degrees: f64,
    pub extrusion_length_m: f64,
    pub orientation: VoidOrientation,
    pub profile: VoidProfile,
    /// Optional host element ID; validated to exist in project when specified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_element_id: Option<u64>,
}

impl Default for VoidOpeningSpec {
    fn default() -> Self {
        Self {
            position: [0., 0., 1.2],
            rotation_degrees: 0.,
            extrusion_length_m: 0.5,
            orientation: VoidOrientation::Horizontal,
            profile: VoidProfile::default(),
            host_element_id: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoidOpeningSnapshot {
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub void_volume_m3: f64,
    pub nominal_area_m2: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedVoidOpening {
    pub identity: GeometryIdentity,
    pub geometry: VoidOpeningSnapshot,
}

fn valid_dim(v: f64) -> bool {
    v.is_finite() && (MIN_DIM_M..=MAX_DIM_M).contains(&v)
}

fn build_profile_2d(profile: &VoidProfile) -> Result<(Vec<[f64; 2]>, f64), String> {
    match *profile {
        VoidProfile::Rectangular { width_m, height_m } => {
            if !valid_dim(width_m) || !valid_dim(height_m) {
                return Err("Void opening width and height must be 0.02..50m".into());
            }
            let hw = width_m * 0.5;
            let hh = height_m * 0.5;
            Ok((
                vec![[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]],
                width_m * height_m,
            ))
        }
        VoidProfile::Circular {
            diameter_m,
            segments,
        } => {
            if !valid_dim(diameter_m) || !(8..=64).contains(&segments) {
                return Err(
                    "Circular void opening diameter must be 0.02..50m with 8..64 segments".into(),
                );
            }
            let r = diameter_m * 0.5;
            let n = usize::from(segments);
            let mut pts = Vec::with_capacity(n);
            for i in 0..n {
                let a = std::f64::consts::TAU * (i as f64) / (n as f64);
                pts.push([r * a.cos(), r * a.sin()]);
            }
            let area = 0.5 * (n as f64) * r * r * (std::f64::consts::TAU / n as f64).sin();
            Ok((pts, area))
        }
    }
}

fn build_closed_prism(ring_a: &[V], ring_b: &[V]) -> SurfaceMesh {
    let n = ring_a.len();
    let mut triangles = Vec::with_capacity(4 * n - 4);
    let mut edges = Vec::with_capacity(3 * n);
    // Side quads
    for i in 0..n {
        let j = (i + 1) % n;
        let (a0, a1, b0, b1) = (ring_a[i], ring_a[j], ring_b[i], ring_b[j]);
        triangles.push([a0, a1, b1]);
        triangles.push([a0, b1, b0]);
        edges.push([a0, a1]);
        edges.push([b0, b1]);
        edges.push([a0, b0]);
    }
    // Convex fan caps (ring_a reversed, ring_b forward)
    for i in 1..(n - 1) {
        triangles.push([ring_a[0], ring_a[i + 1], ring_a[i]]);
        triangles.push([ring_b[0], ring_b[i], ring_b[i + 1]]);
    }
    SurfaceMesh { triangles, edges }
}

impl VoidOpeningSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot(0.).map(|_| ())
    }

    pub fn snapshot(&self, story_elevation: f64) -> Result<VoidOpeningSnapshot, String> {
        if !story_elevation.is_finite()
            || self
                .position
                .iter()
                .any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M)
            || !self.rotation_degrees.is_finite()
            || !valid_dim(self.extrusion_length_m)
        {
            return Err("Void opening position, rotation or extrusion length is invalid".into());
        }
        let (profile_pts, section_area) = build_profile_2d(&self.profile)?;
        let (sin, cos) = self
            .rotation_degrees
            .rem_euclid(360.)
            .to_radians()
            .sin_cos();
        let center = V::new(
            self.position[0],
            self.position[1],
            story_elevation + self.position[2],
        );
        let half_len = self.extrusion_length_m * 0.5;
        let (ring_a, ring_b): (Vec<V>, Vec<V>) = match self.orientation {
            VoidOrientation::Vertical => {
                // Profile lies in horizontal XY, extruded vertically along +Z.
                let map = |u: f64, v: f64, dz: f64| {
                    center + V::new(u * cos - v * sin, u * sin + v * cos, dz)
                };
                (
                    profile_pts
                        .iter()
                        .map(|&[u, v]| map(u, v, -half_len))
                        .collect(),
                    profile_pts
                        .iter()
                        .map(|&[u, v]| map(u, v, half_len))
                        .collect(),
                )
            }
            VoidOrientation::Horizontal => {
                // Profile lies in local XZ (u along wall tangent, v vertical), extruded along local -Y..+Y.
                // Tangent = (cos, sin, 0), extrude axis = (-sin, cos, 0).
                // Ensure outward normals: (tangent x up) = (sin, -cos, 0) = -extrude; so ring_a at +half_len -> ring_b at -half_len gives outward normals.
                let map = |u: f64, w: f64, dz: f64| {
                    center + V::new(u * cos - w * sin, u * sin + w * cos, dz)
                };
                (
                    profile_pts
                        .iter()
                        .map(|&[u, dz]| map(u, half_len, dz))
                        .collect(),
                    profile_pts
                        .iter()
                        .map(|&[u, dz]| map(u, -half_len, dz))
                        .collect(),
                )
            }
        };
        let mesh = build_closed_prism(&ring_a, &ring_b);
        let metrics = crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
        if metrics
            .bounds
            .iter()
            .any(|p| !p.is_finite() || p.abs().max_element() >= WORLD_LIMIT_M)
        {
            return Err("Void opening exceeds model coordinate limits".into());
        }
        // Plan footprint rectangle/polygon
        let plan_path: Vec<Point> = match self.orientation {
            VoidOrientation::Vertical => ring_a.iter().map(|v| Point::new(v.x, v.y)).collect(),
            VoidOrientation::Horizontal => {
                let half_u = match self.profile {
                    VoidProfile::Rectangular { width_m, .. } => width_m * 0.5,
                    VoidProfile::Circular { diameter_m, .. } => diameter_m * 0.5,
                };
                let to_pt = |u: f64, w: f64| {
                    Point::new(center.x + u * cos - w * sin, center.y + u * sin + w * cos)
                };
                vec![
                    to_pt(-half_u, -half_len),
                    to_pt(half_u, -half_len),
                    to_pt(half_u, half_len),
                    to_pt(-half_u, half_len),
                ]
            }
        };
        let plan_triangles = crate::geometry::triangulate_polygon(&plan_path);
        Ok(VoidOpeningSnapshot {
            mesh,
            bounds: metrics.bounds,
            plan_paths: vec![plan_path],
            plan_triangles,
            void_volume_m3: section_area * self.extrusion_length_m,
            nominal_area_m2: section_area,
        })
    }

    pub fn translate_unchecked(&mut self, offset: Point) {
        self.position[0] += offset.x;
        self.position[1] += offset.y;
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
            return Err("Invalid void opening transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let x = (self.position[0] - origin.x) * scale * if mirror { -1. } else { 1. };
        let y = (self.position[1] - origin.y) * scale;
        let mut next = self.clone();
        next.position = [
            origin.x + x * cos - y * sin + offset.x,
            origin.y + x * sin + y * cos + offset.y,
            self.position[2] * scale,
        ];
        next.rotation_degrees = (if mirror {
            180. - self.rotation_degrees
        } else {
            self.rotation_degrees
        } + angle_degrees)
            .rem_euclid(360.);
        next.extrusion_length_m *= scale;
        match &mut next.profile {
            VoidProfile::Rectangular { width_m, height_m } => {
                *width_m *= scale;
                *height_m *= scale;
            }
            VoidProfile::Circular { diameter_m, .. } => {
                *diameter_m *= scale;
            }
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}

impl VoidOpeningSnapshot {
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

pub fn derive(
    project: &Project,
    element: &Element,
) -> Result<DerivedVoidOpening, GeometryDiagnostic> {
    let Shape::VoidOpening { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_VOID_OPENING",
            "shape",
            "Element is not a Void Opening",
        ));
    };
    if let Some(host_id) = spec.host_element_id
        && !project
            .elements
            .iter()
            .any(|e| e.id == host_id && e.id != element.id)
    {
        return Err(GeometryDiagnostic::error(
            element.id,
            "VOID_OPENING_HOST_MISSING",
            "host_element_id",
            "Referenced host element does not exist",
        ));
    }
    let elevation = project.elevation(element.story);
    let geometry = spec
        .snapshot(elevation)
        .map_err(|m| GeometryDiagnostic::error(element.id, "INVALID_VOID_OPENING", "spec", m))?;
    let identity = crate::derived_geometry::identity(
        element.id,
        &element.shape,
        elevation,
        VOID_OPENING_DERIVATION_VERSION,
    )
    .map_err(|m| GeometryDiagnostic::error(element.id, "VOID_OPENING_IDENTITY", "identity", m))?;
    Ok(DerivedVoidOpening { identity, geometry })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangular_and_circular_void_openings_derive_closed_solids_and_volume() {
        let rect = VoidOpeningSpec::default();
        let snap = rect.snapshot(3.2).unwrap();
        assert!((snap.void_volume_m3 - 0.8 * 0.8 * 0.5).abs() < 1e-9);
        assert!((snap.bounds[0].z - (3.2 + 1.2 - 0.4)).abs() < 1e-9);
        assert!(snap.ray_hit(V::new(0., -3., 4.4), V::Y).is_some());

        let circ = VoidOpeningSpec {
            orientation: VoidOrientation::Vertical,
            extrusion_length_m: 0.3,
            profile: VoidProfile::Circular {
                diameter_m: 1.0,
                segments: 24,
            },
            ..Default::default()
        };
        let csnap = circ.snapshot(0.).unwrap();
        assert!(csnap.void_volume_m3 > 0.22 && csnap.void_volume_m3 < 0.24);
        assert!(csnap.clipped(None, Some((1.1, 1.3))).is_ok());

        let mut bad = rect;
        bad.extrusion_length_m = 0.;
        assert!(bad.validate().is_err());
    }
}

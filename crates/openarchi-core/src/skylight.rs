//! Original Skylight roof-window element; optionally aligns to a host Roof plane.
use crate::{
    derived_geometry::{GeometryDiagnostic, GeometryIdentity, SurfaceMesh},
    model::{Element, Point, Project, Shape},
};
use glam::DVec3 as V;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const SKYLIGHT_DERIVATION_VERSION: u32 = 1;
const WORLD_LIMIT_M: f64 = 100_000.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialRole {
    Frame,
    Glass,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkylightSpec {
    /// Center in project XY metres.
    #[schemars(with = "crate::automation_registry::XY")]
    pub center: Point,
    pub width_m: f64,
    pub length_m: f64,
    pub frame_width_m: f64,
    pub frame_depth_m: f64,
    pub glass_thickness_m: f64,
    /// Slope rise direction azimuth in degrees (0 = +X, 90 = +Y).
    pub azimuth_degrees: f64,
    /// Pitch angle in degrees (0..75).
    pub pitch_degrees: f64,
    /// Vertical offset relative to owning story (used when host_roof is None).
    pub elevation_offset_m: f64,
    /// Optional host Roof ID; when set, center elevation and pitch follow the roof plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_roof: Option<u64>,
}

impl Default for SkylightSpec {
    fn default() -> Self {
        Self {
            center: Point::new(0., 0.),
            width_m: 1.2,
            length_m: 1.5,
            frame_width_m: 0.08,
            frame_depth_m: 0.14,
            glass_thickness_m: 0.024,
            azimuth_degrees: 90.,
            pitch_degrees: 25.,
            elevation_offset_m: 3.0,
            host_roof: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkylightComponent {
    pub material_role: MaterialRole,
    pub mesh: SurfaceMesh,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkylightSnapshot {
    pub components: Vec<SkylightComponent>,
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub nominal_area_m2: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedSkylight {
    pub identity: GeometryIdentity,
    pub geometry: SkylightSnapshot,
}

fn oriented_box(
    origin: V,
    ux: V,
    uy: V,
    uz: V,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    z0: f64,
    z1: f64,
) -> SurfaceMesh {
    let p = |x: f64, y: f64, z: f64| origin + ux * x + uy * y + uz * z;
    let c = [
        p(x0, y0, z0),
        p(x1, y0, z0),
        p(x1, y1, z0),
        p(x0, y1, z0),
        p(x0, y0, z1),
        p(x1, y0, z1),
        p(x1, y1, z1),
        p(x0, y1, z1),
    ];
    let triangles = vec![
        [c[0], c[2], c[1]],
        [c[0], c[3], c[2]],
        [c[4], c[5], c[6]],
        [c[4], c[6], c[7]],
        [c[0], c[1], c[5]],
        [c[0], c[5], c[4]],
        [c[1], c[2], c[6]],
        [c[1], c[6], c[5]],
        [c[2], c[3], c[7]],
        [c[2], c[7], c[6]],
        [c[3], c[0], c[4]],
        [c[3], c[4], c[7]],
    ];
    let edges = vec![
        [c[0], c[1]],
        [c[1], c[2]],
        [c[2], c[3]],
        [c[3], c[0]],
        [c[4], c[5]],
        [c[5], c[6]],
        [c[6], c[7]],
        [c[7], c[4]],
        [c[0], c[4]],
        [c[1], c[5]],
        [c[2], c[6]],
        [c[3], c[7]],
    ];
    SurfaceMesh { triangles, edges }
}

impl SkylightSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot_resolved(
            self.elevation_offset_m,
            self.azimuth_degrees,
            self.pitch_degrees,
        )
        .map(|_| ())
    }

    pub fn snapshot_resolved(
        &self,
        center_z: f64,
        azimuth_deg: f64,
        pitch_deg: f64,
    ) -> Result<SkylightSnapshot, String> {
        if !self.center.finite()
            || self.center.x.abs() >= WORLD_LIMIT_M
            || self.center.y.abs() >= WORLD_LIMIT_M
            || !center_z.is_finite()
            || center_z.abs() >= WORLD_LIMIT_M
            || !azimuth_deg.is_finite()
            || !pitch_deg.is_finite()
            || !(0. ..=75.).contains(&pitch_deg)
            || !self.width_m.is_finite()
            || !(0.2..=20.).contains(&self.width_m)
            || !self.length_m.is_finite()
            || !(0.2..=20.).contains(&self.length_m)
            || !self.frame_width_m.is_finite()
            || !(0.01..=0.5).contains(&self.frame_width_m)
            || !self.frame_depth_m.is_finite()
            || !(0.02..=1.0).contains(&self.frame_depth_m)
            || !self.glass_thickness_m.is_finite()
            || !(0.002..=0.2).contains(&self.glass_thickness_m)
            || self.glass_thickness_m > self.frame_depth_m
            || self.width_m <= 2. * self.frame_width_m + 0.02
            || self.length_m <= 2. * self.frame_width_m + 0.02
        {
            return Err("Skylight dimensions, slope or elevation are invalid".into());
        }
        let (az_s, az_c) = azimuth_deg.to_radians().sin_cos();
        let (p_s, p_c) = pitch_deg.to_radians().sin_cos();
        // Local slope basis: uy runs up-slope, ux runs horizontal along ridge, uz is roof normal.
        let horiz_up = V::new(az_c, az_s, 0.);
        let ux = V::new(az_s, -az_c, 0.);
        let uy = horiz_up * p_c + V::Z * p_s;
        let uz = ux.cross(uy).normalize();
        let origin = V::new(self.center.x, self.center.y, center_z);
        let hw = self.width_m * 0.5;
        let hl = self.length_m * 0.5;
        let fw = self.frame_width_m;
        let fd = self.frame_depth_m;
        let gd = self.glass_thickness_m;

        let part_defs = [
            (MaterialRole::Frame, -hw, hw, -hl, -hl + fw, 0., fd),
            (MaterialRole::Frame, -hw, hw, hl - fw, hl, 0., fd),
            (
                MaterialRole::Frame,
                -hw,
                -hw + fw,
                -hl + fw,
                hl - fw,
                0.,
                fd,
            ),
            (MaterialRole::Frame, hw - fw, hw, -hl + fw, hl - fw, 0., fd),
            (
                MaterialRole::Glass,
                -hw + fw,
                hw - fw,
                -hl + fw,
                hl - fw,
                (fd - gd) * 0.5,
                (fd + gd) * 0.5,
            ),
        ];

        let mut components = Vec::with_capacity(part_defs.len());
        let mut combined = SurfaceMesh::default();
        let mut bounds = [V::splat(f64::INFINITY), V::splat(f64::NEG_INFINITY)];
        for (role, x0, x1, y0, y1, z0, z1) in part_defs {
            let mesh = oriented_box(origin, ux, uy, uz, x0, x1, y0, y1, z0, z1);
            let m = crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
            bounds[0] = bounds[0].min(m.bounds[0]);
            bounds[1] = bounds[1].max(m.bounds[1]);
            combined.triangles.extend_from_slice(&mesh.triangles);
            combined.edges.extend_from_slice(&mesh.edges);
            components.push(SkylightComponent {
                material_role: role,
                mesh,
            });
        }
        let proj = |x: f64, y: f64| {
            let v = origin + ux * x + uy * y;
            Point::new(v.x, v.y)
        };
        let outer = vec![proj(-hw, -hl), proj(hw, -hl), proj(hw, hl), proj(-hw, hl)];
        let inner = vec![
            proj(-hw + fw, -hl + fw),
            proj(hw - fw, -hl + fw),
            proj(hw - fw, hl - fw),
            proj(-hw + fw, hl - fw),
        ];
        let plan_triangles = crate::geometry::triangulate_polygon(&outer);
        Ok(SkylightSnapshot {
            components,
            mesh: combined,
            bounds,
            plan_paths: vec![outer, inner],
            plan_triangles,
            nominal_area_m2: self.width_m * self.length_m,
        })
    }

    pub fn translate_unchecked(&mut self, offset: Point) {
        self.center.x += offset.x;
        self.center.y += offset.y;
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
            return Err("Invalid Skylight transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let x = (self.center.x - origin.x) * scale * if mirror { -1. } else { 1. };
        let y = (self.center.y - origin.y) * scale;
        let mut next = self.clone();
        next.center = Point::new(
            origin.x + x * cos - y * sin + offset.x,
            origin.y + x * sin + y * cos + offset.y,
        );
        next.azimuth_degrees = (if mirror {
            180. - self.azimuth_degrees
        } else {
            self.azimuth_degrees
        } + angle_degrees)
            .rem_euclid(360.);
        next.width_m *= scale;
        next.length_m *= scale;
        next.frame_width_m *= scale;
        next.frame_depth_m *= scale;
        next.glass_thickness_m *= scale;
        next.elevation_offset_m *= scale;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

impl SkylightComponent {
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        z_range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, String> {
        if polygon.is_none() && z_range.is_none() {
            return Ok(self.mesh.clone());
        }
        crate::cutaway_view::clip_closed_surface(&self.mesh, polygon, z_range)
    }
}

impl SkylightSnapshot {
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
        let mut out = SurfaceMesh::default();
        for c in &self.components {
            let m = c.clipped(polygon, z_range)?;
            out.triangles.extend_from_slice(&m.triangles);
            out.edges.extend_from_slice(&m.edges);
        }
        Ok(out)
    }
}

pub fn derive(project: &Project, element: &Element) -> Result<DerivedSkylight, GeometryDiagnostic> {
    let Shape::Skylight { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_SKYLIGHT",
            "shape",
            "Element is not a Skylight",
        ));
    };
    let (center_z, azimuth, pitch) = if let Some(roof_id) = spec.host_roof {
        let roof = project
            .elements
            .iter()
            .find(|e| e.id == roof_id)
            .ok_or_else(|| {
                GeometryDiagnostic::error(
                    element.id,
                    "SKYLIGHT_HOST_MISSING",
                    "host_roof",
                    "Host roof does not exist",
                )
            })?;
        let Shape::Roof { spec: r } = &roof.shape else {
            return Err(GeometryDiagnostic::error(
                element.id,
                "SKYLIGHT_HOST_NOT_ROOF",
                "host_roof",
                "Skylight host must be a Roof",
            ));
        };
        let roof_elev = project.elevation(roof.story);
        let z = r.bottom(spec.center, roof_elev);
        let dx = r.pivot_end.x - r.pivot_start.x;
        let dy = r.pivot_end.y - r.pivot_start.y;
        let (nx, ny) = if r.rise_left { (-dy, dx) } else { (dy, -dx) };
        let az = ny.atan2(nx).to_degrees().rem_euclid(360.);
        (z, az, r.pitch.abs().min(75.))
    } else {
        (
            project.elevation(element.story) + spec.elevation_offset_m,
            spec.azimuth_degrees,
            spec.pitch_degrees,
        )
    };
    let geometry = spec
        .snapshot_resolved(center_z, azimuth, pitch)
        .map_err(|m| GeometryDiagnostic::error(element.id, "INVALID_SKYLIGHT", "spec", m))?;
    let identity = crate::derived_geometry::identity(
        element.id,
        &(&element.shape, center_z, azimuth, pitch),
        0.,
        SKYLIGHT_DERIVATION_VERSION,
    )
    .map_err(|m| GeometryDiagnostic::error(element.id, "SKYLIGHT_IDENTITY", "identity", m))?;
    Ok(DerivedSkylight { identity, geometry })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skylight_derives_pitched_frame_and_glass_and_clips() {
        let spec = SkylightSpec::default();
        let snap = spec
            .snapshot_resolved(
                spec.elevation_offset_m,
                spec.azimuth_degrees,
                spec.pitch_degrees,
            )
            .unwrap();
        assert_eq!(snap.components.len(), 5);
        assert!((snap.nominal_area_m2 - 1.8).abs() < 1e-9);
        assert!(snap.ray_hit(V::new(0., 0., 10.), V::NEG_Z).is_some());
        assert!(snap.clipped(None, Some((2.8, 3.3))).is_ok());

        let mut bad = spec;
        bad.pitch_degrees = 85.;
        assert!(bad.validate().is_err());
    }
}

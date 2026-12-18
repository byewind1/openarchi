//! Original L-shaped Corner-Window element with two wings, frames, glass and optional corner post.
use crate::{
    derived_geometry::{GeometryDiagnostic, GeometryIdentity, SurfaceMesh},
    model::{Element, Point, Project, Shape},
};
use glam::DVec3 as V;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const CORNER_WINDOW_DERIVATION_VERSION: u32 = 1;
const WORLD_LIMIT_M: f64 = 100_000.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialRole {
    Frame,
    Glass,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CornerWindowSpec {
    /// Corner intersection point in project XY metres.
    #[schemars(with = "crate::automation_registry::XY")]
    pub corner: Point,
    pub wing1_angle_degrees: f64,
    pub wing2_angle_degrees: f64,
    pub wing1_length_m: f64,
    pub wing2_length_m: f64,
    pub height_m: f64,
    pub sill_height_m: f64,
    pub frame_width_m: f64,
    pub frame_depth_m: f64,
    pub glass_thickness_m: f64,
    pub corner_post: bool,
}

impl Default for CornerWindowSpec {
    fn default() -> Self {
        Self {
            corner: Point::new(0., 0.),
            wing1_angle_degrees: 0.,
            wing2_angle_degrees: 90.,
            wing1_length_m: 1.5,
            wing2_length_m: 1.5,
            height_m: 1.5,
            sill_height_m: 0.9,
            frame_width_m: 0.06,
            frame_depth_m: 0.14,
            glass_thickness_m: 0.02,
            corner_post: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CornerWindowComponent {
    pub material_role: MaterialRole,
    pub mesh: SurfaceMesh,
    pub plan_path: Vec<Point>,
    bottom: f64,
    height: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CornerWindowSnapshot {
    pub components: Vec<CornerWindowComponent>,
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub nominal_area_m2: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedCornerWindow {
    pub identity: GeometryIdentity,
    pub geometry: CornerWindowSnapshot,
}

fn prism(
    path: &[Point],
    bottom: f64,
    height: f64,
    clip: Option<&[Point]>,
    z_range: Option<(f64, f64)>,
) -> Result<SurfaceMesh, String> {
    crate::geometry_validation::validate_clip_context(clip, z_range)?;
    let mut coords: Vec<(f64, f64)> = path.iter().map(|p| (p.x, p.y)).collect();
    coords.push(coords[0]);
    let poly = geo::Polygon::new(geo::LineString::from(coords), vec![]);
    let lo = path
        .iter()
        .fold(Point::new(f64::INFINITY, f64::INFINITY), |a, p| {
            Point::new(a.x.min(p.x), a.y.min(p.y))
        });
    let hi = path
        .iter()
        .fold(Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY), |a, p| {
            Point::new(a.x.max(p.x), a.y.max(p.y))
        });
    let mesh = crate::sloped_prism::mesh(
        geo::MultiPolygon(vec![poly]),
        (lo, hi),
        height,
        |_| bottom,
        clip,
        z_range,
    );
    if !mesh.triangles.is_empty() {
        crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
    }
    Ok(mesh)
}

impl CornerWindowComponent {
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        z_range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, String> {
        if polygon.is_none() && z_range.is_none() {
            return Ok(self.mesh.clone());
        }
        prism(&self.plan_path, self.bottom, self.height, polygon, z_range)
    }
}

impl CornerWindowSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot(0.).map(|_| ())
    }

    pub fn snapshot(&self, story_elevation: f64) -> Result<CornerWindowSnapshot, String> {
        if !story_elevation.is_finite()
            || !self.corner.finite()
            || self.corner.x.abs() >= WORLD_LIMIT_M
            || self.corner.y.abs() >= WORLD_LIMIT_M
            || !self.wing1_angle_degrees.is_finite()
            || !self.wing2_angle_degrees.is_finite()
            || !self.wing1_length_m.is_finite()
            || !(0.2..=20.).contains(&self.wing1_length_m)
            || !self.wing2_length_m.is_finite()
            || !(0.2..=20.).contains(&self.wing2_length_m)
            || !self.height_m.is_finite()
            || !(0.2..=20.).contains(&self.height_m)
            || !self.sill_height_m.is_finite()
            || self.sill_height_m.abs() >= 100.
            || !self.frame_width_m.is_finite()
            || !(0.01..=0.5).contains(&self.frame_width_m)
            || !self.frame_depth_m.is_finite()
            || !(0.02..=1.0).contains(&self.frame_depth_m)
            || !self.glass_thickness_m.is_finite()
            || !(0.002..=0.2).contains(&self.glass_thickness_m)
            || self.glass_thickness_m > self.frame_depth_m
        {
            return Err("Corner-Window dimensions or angles are invalid".into());
        }
        let angle_diff = (self.wing2_angle_degrees - self.wing1_angle_degrees).rem_euclid(360.);
        if angle_diff < 15. || angle_diff > 345. {
            return Err("Corner-Window wings must form a distinct angle (15..345 degrees)".into());
        }
        if self.height_m <= 2. * self.frame_width_m + 0.02
            || self.wing1_length_m <= 2. * self.frame_width_m + 0.02
            || self.wing2_length_m <= 2. * self.frame_width_m + 0.02
        {
            return Err("Corner-Window clear glazing opening is too small".into());
        }
        let base_z = story_elevation + self.sill_height_m;
        let fw = self.frame_width_m;
        let fd = self.frame_depth_m;
        let gd = self.glass_thickness_m;
        let mut components = Vec::new();
        let mut combined = SurfaceMesh::default();
        let mut bounds = [V::splat(f64::INFINITY), V::splat(f64::NEG_INFINITY)];
        let mut plan_paths = Vec::new();
        let mut plan_triangles = Vec::new();

        let mut push_rect = |role: MaterialRole,
                             angle_deg: f64,
                             u0: f64,
                             u1: f64,
                             depth: f64,
                             z0: f64,
                             h: f64|
         -> Result<(), String> {
            let (sin, cos) = angle_deg.to_radians().sin_cos();
            let at = |u: f64, v: f64| {
                Point::new(
                    self.corner.x + u * cos - v * sin,
                    self.corner.y + u * sin + v * cos,
                )
            };
            let hd = depth * 0.5;
            let path = vec![at(u0, -hd), at(u1, -hd), at(u1, hd), at(u0, hd)];
            let mesh = prism(&path, z0, h, None, None)?;
            let m = crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
            bounds[0] = bounds[0].min(m.bounds[0]);
            bounds[1] = bounds[1].max(m.bounds[1]);
            plan_triangles.extend(crate::geometry::triangulate_polygon(&path));
            plan_paths.push(path.clone());
            combined.triangles.extend_from_slice(&mesh.triangles);
            combined.edges.extend_from_slice(&mesh.edges);
            components.push(CornerWindowComponent {
                material_role: role,
                mesh,
                plan_path: path,
                bottom: z0,
                height: h,
            });
            Ok(())
        };

        for (angle, len) in [
            (self.wing1_angle_degrees, self.wing1_length_m),
            (self.wing2_angle_degrees, self.wing2_length_m),
        ] {
            // Sill & head rails
            push_rect(MaterialRole::Frame, angle, 0., len, fd, base_z, fw)?;
            push_rect(
                MaterialRole::Frame,
                angle,
                0.,
                len,
                fd,
                base_z + self.height_m - fw,
                fw,
            )?;
            // Far jamb
            push_rect(
                MaterialRole::Frame,
                angle,
                len - fw,
                len,
                fd,
                base_z + fw,
                self.height_m - 2. * fw,
            )?;
            // Glazing pane
            let inner_start = if self.corner_post { fw * 0.5 } else { 0. };
            push_rect(
                MaterialRole::Glass,
                angle,
                inner_start,
                len - fw,
                gd,
                base_z + fw,
                self.height_m - 2. * fw,
            )?;
        }
        if self.corner_post {
            let half = fd * 0.5;
            let path = vec![
                Point::new(self.corner.x - half, self.corner.y - half),
                Point::new(self.corner.x + half, self.corner.y - half),
                Point::new(self.corner.x + half, self.corner.y + half),
                Point::new(self.corner.x - half, self.corner.y + half),
            ];
            let mesh = prism(&path, base_z, self.height_m, None, None)?;
            let m = crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
            bounds[0] = bounds[0].min(m.bounds[0]);
            bounds[1] = bounds[1].max(m.bounds[1]);
            plan_triangles.extend(crate::geometry::triangulate_polygon(&path));
            plan_paths.push(path.clone());
            combined.triangles.extend_from_slice(&mesh.triangles);
            combined.edges.extend_from_slice(&mesh.edges);
            components.push(CornerWindowComponent {
                material_role: MaterialRole::Frame,
                mesh,
                plan_path: path,
                bottom: base_z,
                height: self.height_m,
            });
        }
        Ok(CornerWindowSnapshot {
            components,
            mesh: combined,
            bounds,
            plan_paths,
            plan_triangles,
            nominal_area_m2: (self.wing1_length_m + self.wing2_length_m) * self.height_m,
        })
    }

    pub fn translate_unchecked(&mut self, offset: Point) {
        self.corner.x += offset.x;
        self.corner.y += offset.y;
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
            return Err("Invalid Corner-Window transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let x = (self.corner.x - origin.x) * scale * if mirror { -1. } else { 1. };
        let y = (self.corner.y - origin.y) * scale;
        let mut next = self.clone();
        next.corner = Point::new(
            origin.x + x * cos - y * sin + offset.x,
            origin.y + x * sin + y * cos + offset.y,
        );
        let rot = |a: f64| (if mirror { 180. - a } else { a } + angle_degrees).rem_euclid(360.);
        next.wing1_angle_degrees = rot(self.wing1_angle_degrees);
        next.wing2_angle_degrees = rot(self.wing2_angle_degrees);
        next.wing1_length_m *= scale;
        next.wing2_length_m *= scale;
        next.height_m *= scale;
        next.sill_height_m *= scale;
        next.frame_width_m *= scale;
        next.frame_depth_m *= scale;
        next.glass_thickness_m *= scale;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

impl CornerWindowSnapshot {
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

pub fn derive(
    project: &Project,
    element: &Element,
) -> Result<DerivedCornerWindow, GeometryDiagnostic> {
    let Shape::CornerWindow { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_CORNER_WINDOW",
            "shape",
            "Element is not a Corner-Window",
        ));
    };
    let elevation = project.elevation(element.story);
    let geometry = spec
        .snapshot(elevation)
        .map_err(|m| GeometryDiagnostic::error(element.id, "INVALID_CORNER_WINDOW", "spec", m))?;
    let identity = crate::derived_geometry::identity(
        element.id,
        &element.shape,
        elevation,
        CORNER_WINDOW_DERIVATION_VERSION,
    )
    .map_err(|m| GeometryDiagnostic::error(element.id, "CORNER_WINDOW_IDENTITY", "identity", m))?;
    Ok(DerivedCornerWindow { identity, geometry })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_window_derives_both_wings_optional_post_and_clip() {
        let with_post = CornerWindowSpec::default();
        let snap = with_post.snapshot(0.).unwrap();
        assert_eq!(snap.components.len(), 9);
        assert!((snap.nominal_area_m2 - 4.5).abs() < 1e-9);
        assert!(snap.ray_hit(V::new(0.8, -2., 1.5), V::Y).is_some());
        assert!(snap.clipped(None, Some((1.0, 2.0))).is_ok());

        let without_post = CornerWindowSpec {
            corner_post: false,
            ..with_post
        };
        assert_eq!(without_post.snapshot(0.).unwrap().components.len(), 8);

        let mut bad = with_post;
        bad.wing2_angle_degrees = 5.;
        assert!(bad.validate().is_err());
    }
}

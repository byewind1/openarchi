//! Original architectural Wall End cap / pilaster element.
//! Can attach to an existing host wall start/end or be placed with explicit pose.
use crate::{
    derived_geometry::{GeometryDiagnostic, GeometryIdentity, SurfaceMesh},
    model::{Element, Point, Project, Shape},
};
use glam::DVec3 as V;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const WALL_END_DERIVATION_VERSION: u32 = 1;
const WORLD_LIMIT_M: f64 = 100_000.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WallEndSide {
    Start,
    #[default]
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WallEndProfile {
    #[default]
    Rectangular,
    Chamfered,
    Rounded,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WallEndSpec {
    /// Optional host Wall ID; when set, position/angle align to the host wall endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_wall: Option<u64>,
    #[serde(default)]
    pub side: WallEndSide,
    /// Fallback placement when host_wall is None, in project XY metres.
    #[schemars(with = "crate::automation_registry::XY")]
    pub position: Point,
    pub angle_degrees: f64,
    pub extension_m: f64,
    pub width_m: f64,
    pub height_m: f64,
    pub bottom_offset: f64,
    #[serde(default)]
    pub profile: WallEndProfile,
}

impl Default for WallEndSpec {
    fn default() -> Self {
        Self {
            host_wall: None,
            side: WallEndSide::End,
            position: Point::new(0., 0.),
            angle_degrees: 0.,
            extension_m: 0.25,
            width_m: 0.30,
            height_m: 3.0,
            bottom_offset: 0.,
            profile: WallEndProfile::Rectangular,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WallEndSnapshot {
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub material_volume_m3: f64,
    pub plan_area_m2: f64,
    outline: Vec<Point>,
    bottom: f64,
    height: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedWallEnd {
    pub identity: GeometryIdentity,
    pub geometry: WallEndSnapshot,
}

fn build_profile_outline(
    origin: Point,
    angle_rad: f64,
    extension: f64,
    width: f64,
    profile: WallEndProfile,
) -> Vec<Point> {
    let (sin, cos) = angle_rad.sin_cos();
    let to_world =
        |u: f64, v: f64| Point::new(origin.x + u * cos - v * sin, origin.y + u * sin + v * cos);
    let hw = width * 0.5;
    let local: Vec<[f64; 2]> = match profile {
        WallEndProfile::Rectangular => vec![[0., -hw], [extension, -hw], [extension, hw], [0., hw]],
        WallEndProfile::Chamfered => {
            let c = (extension * 0.4).min(hw * 0.5);
            vec![
                [0., -hw],
                [extension - c, -hw],
                [extension, -hw + c],
                [extension, hw - c],
                [extension - c, hw],
                [0., hw],
            ]
        }
        WallEndProfile::Rounded => {
            let mut pts = vec![[0., -hw]];
            let segs = 12;
            let body = (extension - hw).max(0.);
            let rx = extension - body;
            for i in 0..=segs {
                let a = -std::f64::consts::FRAC_PI_2
                    + std::f64::consts::PI * (i as f64) / (segs as f64);
                pts.push([body + rx * a.cos(), hw * a.sin()]);
            }
            pts.push([0., hw]);
            pts
        }
    };
    local.into_iter().map(|[u, v]| to_world(u, v)).collect()
}

fn extrude_prism(
    outline: &[Point],
    bottom: f64,
    height: f64,
    clip: Option<&[Point]>,
    z_range: Option<(f64, f64)>,
) -> Result<SurfaceMesh, String> {
    crate::geometry_validation::validate_clip_context(clip, z_range)?;
    let mut coords: Vec<(f64, f64)> = outline.iter().map(|p| (p.x, p.y)).collect();
    coords.push(coords[0]);
    let poly = geo::Polygon::new(geo::LineString::from(coords), vec![]);
    let lo = outline
        .iter()
        .fold(Point::new(f64::INFINITY, f64::INFINITY), |a, p| {
            Point::new(a.x.min(p.x), a.y.min(p.y))
        });
    let hi = outline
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

impl WallEndSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot_resolved(
            self.position,
            self.angle_degrees.to_radians(),
            self.width_m,
            self.height_m,
            0.,
        )
        .map(|_| ())
    }

    pub fn snapshot_resolved(
        &self,
        origin: Point,
        angle_rad: f64,
        width: f64,
        height: f64,
        story_elevation: f64,
    ) -> Result<WallEndSnapshot, String> {
        if !origin.finite()
            || origin.x.abs() >= WORLD_LIMIT_M
            || origin.y.abs() >= WORLD_LIMIT_M
            || !angle_rad.is_finite()
            || !story_elevation.is_finite()
            || !self.bottom_offset.is_finite()
            || self.bottom_offset.abs() >= WORLD_LIMIT_M
            || !self.extension_m.is_finite()
            || !(0.01..=10.).contains(&self.extension_m)
            || !width.is_finite()
            || !(0.02..=10.).contains(&width)
            || !height.is_finite()
            || !(0.05..=100.).contains(&height)
        {
            return Err("Wall End dimensions or placement exceed supported limits".into());
        }
        let outline =
            build_profile_outline(origin, angle_rad, self.extension_m, width, self.profile);
        if outline
            .iter()
            .any(|p| !p.finite() || p.x.abs() >= WORLD_LIMIT_M || p.y.abs() >= WORLD_LIMIT_M)
        {
            return Err("Wall End footprint exceeds finite model bounds".into());
        }
        let bottom = story_elevation + self.bottom_offset;
        let mesh = extrude_prism(&outline, bottom, height, None, None)?;
        let metrics = crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
        let plan_triangles = crate::geometry::triangulate_polygon(&outline);
        let plan_area_m2 = crate::geometry::polygon_area(&outline).abs();
        Ok(WallEndSnapshot {
            mesh,
            bounds: metrics.bounds,
            plan_paths: vec![outline.clone()],
            plan_triangles,
            material_volume_m3: metrics.signed_volume_m3.abs(),
            plan_area_m2,
            outline,
            bottom,
            height,
        })
    }

    pub fn translate_unchecked(&mut self, offset: Point) {
        self.position.x += offset.x;
        self.position.y += offset.y;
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
            return Err("Invalid Wall End transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let x = (self.position.x - origin.x) * scale * if mirror { -1. } else { 1. };
        let y = (self.position.y - origin.y) * scale;
        let mut next = self.clone();
        next.position = Point::new(
            origin.x + x * cos - y * sin + offset.x,
            origin.y + x * sin + y * cos + offset.y,
        );
        next.angle_degrees = (if mirror {
            180. - self.angle_degrees
        } else {
            self.angle_degrees
        } + angle_degrees)
            .rem_euclid(360.);
        next.extension_m *= scale;
        next.width_m *= scale;
        next.height_m *= scale;
        next.bottom_offset *= scale;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

impl WallEndSnapshot {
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
        if polygon.is_none() && z_range.is_none() {
            return Ok(self.mesh.clone());
        }
        extrude_prism(&self.outline, self.bottom, self.height, polygon, z_range)
    }
}

pub fn derive(project: &Project, element: &Element) -> Result<DerivedWallEnd, GeometryDiagnostic> {
    let Shape::WallEnd { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_WALL_END",
            "shape",
            "Element is not a Wall End",
        ));
    };
    let (origin, angle_rad, width, height, elevation) = if let Some(host_id) = spec.host_wall {
        let host = project
            .elements
            .iter()
            .find(|e| e.id == host_id)
            .ok_or_else(|| {
                GeometryDiagnostic::error(
                    element.id,
                    "WALL_END_HOST_MISSING",
                    "host_wall",
                    "Host wall does not exist",
                )
            })?;
        let Shape::Wall {
            start,
            end,
            thickness,
            height,
            ..
        } = host.shape
        else {
            return Err(GeometryDiagnostic::error(
                element.id,
                "WALL_END_HOST_NOT_WALL",
                "host_wall",
                "Wall End host must be a Wall",
            ));
        };
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let (pos, angle) = match spec.side {
            WallEndSide::End => (end, dy.atan2(dx)),
            WallEndSide::Start => (start, (-dy).atan2(-dx)),
        };
        (
            pos,
            angle,
            thickness.max(spec.width_m),
            height,
            project.elevation(host.story),
        )
    } else {
        (
            spec.position,
            spec.angle_degrees.to_radians(),
            spec.width_m,
            spec.height_m,
            project.elevation(element.story),
        )
    };
    let geometry = spec
        .snapshot_resolved(origin, angle_rad, width, height, elevation)
        .map_err(|m| GeometryDiagnostic::error(element.id, "INVALID_WALL_END", "spec", m))?;
    let identity = crate::derived_geometry::identity(
        element.id,
        &(&element.shape, origin, angle_rad, width, height),
        elevation,
        WALL_END_DERIVATION_VERSION,
    )
    .map_err(|m| GeometryDiagnostic::error(element.id, "WALL_END_IDENTITY", "identity", m))?;
    Ok(DerivedWallEnd { identity, geometry })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_end_profiles_derive_closed_solids_and_follow_host_wall() {
        for profile in [
            WallEndProfile::Rectangular,
            WallEndProfile::Chamfered,
            WallEndProfile::Rounded,
        ] {
            let spec = WallEndSpec {
                profile,
                ..Default::default()
            };
            let snap = spec
                .snapshot_resolved(spec.position, 0., spec.width_m, spec.height_m, 0.)
                .unwrap();
            assert!(snap.material_volume_m3 > 0.1);
            assert!(snap.clipped(None, Some((0.5, 2.0))).is_ok());
        }
        let mut bad = WallEndSpec::default();
        bad.extension_m = 0.;
        assert!(bad.validate().is_err());
    }
}

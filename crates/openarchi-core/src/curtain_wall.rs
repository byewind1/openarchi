//! Original single-segment vertical curtain wall. The grid and all components
//! are derived from one spec, never independent project beams/columns/panels.
use crate::{derived_geometry::SurfaceMesh, model::Point};
use glam::DVec3 as V;
use serde::{Deserialize, Serialize};

pub const CURTAIN_WALL_DERIVATION_VERSION: u32 = 1;
pub const MAX_DIVISIONS: u16 = 64;
pub const MAX_COMPONENTS: usize = 1024;
pub const MAX_DERIVED_TRIANGLES: usize = 32768;
pub const MIN_CLEAR_SIZE_M: f64 = 0.001;
const WORLD_LIMIT_M: f64 = 100000.;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct XY {
    x: f64,
    y: f64,
}
fn point<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Point, D::Error> {
    let p = XY::deserialize(d)?;
    Ok(Point::new(p.x, p.y))
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameSection {
    /// In-plane member width; horizontal for vertical frames, vertical for rails.
    pub width_m: f64,
    /// Depth perpendicular to the reference elevation plane, centred on it.
    pub depth_m: f64,
}
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CornerMullion {
    /// Standard boundary frames at both ends (legacy behavior).
    #[default]
    None,
    /// No corner posts; end glass panels run to the mitered seam.
    MiterGlass,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CurtainWallSpec {
    /// Outer boundary endpoints at the bottom, in project XY metres.
    #[serde(deserialize_with = "point")]
    #[schemars(with = "crate::automation_registry::XY")]
    pub start: Point,
    #[serde(deserialize_with = "point")]
    #[schemars(with = "crate::automation_registry::XY")]
    pub end: Point,
    pub bottom_offset: f64,
    pub height: f64,
    #[schemars(range(min = 1, max = 64))]
    pub column_count: u16,
    #[schemars(range(min = 1, max = 64))]
    pub row_count: u16,
    pub boundary_frame: FrameSection,
    pub mullion: FrameSection,
    pub transom: FrameSection,
    pub panel_thickness_m: f64,
    /// Optional display/render surface for boundary frames, mullions and
    /// transoms. Absent keeps the owning element's material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_surface: Option<crate::surfaces::SurfaceId>,
    /// Optional display/render surface for glazing panels. Absent keeps the
    /// owning element's material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_surface: Option<crate::surfaces::SurfaceId>,
    /// Optional exact circular arc for the baseline; None is a straight wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<crate::model::ArcSegment>,
    /// Corner post treatment: `none` keeps standard end frames; `miter_glass`
    /// omits end posts so glazing panels meet at the corner seam.
    #[serde(default, skip_serializing_if = "corner_mullion_is_default")]
    pub corner_mullion: CornerMullion,
}
fn corner_mullion_is_default(value: &CornerMullion) -> bool {
    *value == CornerMullion::None
}
impl Default for CurtainWallSpec {
    fn default() -> Self {
        Self {
            start: Point::new(0., 0.),
            end: Point::new(6., 0.),
            bottom_offset: 0.,
            height: 3.,
            column_count: 3,
            row_count: 2,
            boundary_frame: FrameSection {
                width_m: 0.06,
                depth_m: 0.15,
            },
            mullion: FrameSection {
                width_m: 0.05,
                depth_m: 0.12,
            },
            transom: FrameSection {
                width_m: 0.05,
                depth_m: 0.12,
            },
            panel_thickness_m: 0.006,
            frame_surface: None,
            panel_surface: None,
            arc: None,
            corner_mullion: CornerMullion::None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialRole {
    Frame,
    Glass,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundarySide {
    Start,
    End,
    Bottom,
    Top,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComponentKind {
    Boundary { side: BoundarySide },
    Mullion { index: u16 },
    Transom { index: u16 },
    Panel { column: u16, row: u16 },
}
#[derive(Clone, Debug, PartialEq)]
pub struct CurtainWallComponent {
    pub kind: ComponentKind,
    pub material_role: MaterialRole,
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub plan_path: Vec<Point>,
    pub plan_triangles: Vec<[Point; 3]>,
    /// Component rectangle in baseline-height coordinates: [x0,z0,x1,z1].
    pub local_rect_m: [f64; 4],
    pub depth_m: f64,
    bottom: f64,
    height: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CurtainWallSnapshot {
    pub components: Vec<CurtainWallComponent>,
    /// Concatenated real components, not a boolean-unioned solid.
    pub mesh: SurfaceMesh,
    pub bounds: [V; 2],
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub length_m: f64,
    pub gross_area_m2: f64,
    /// Sum of clear, coplanar glass rectangle areas; excludes frames.
    pub panel_area_m2: f64,
    /// Overlapping frame intersections are not a net material-volume result.
    pub material_volume_m3: Option<f64>,
    pub frame_surface: Option<crate::surfaces::SurfaceId>,
    pub panel_surface: Option<crate::surfaces::SurfaceId>,
}
fn valid_point(p: Point) -> bool {
    p.finite() && p.x.abs() < WORLD_LIMIT_M && p.y.abs() < WORLD_LIMIT_M
}
fn valid_section(s: FrameSection) -> bool {
    [s.width_m, s.depth_m]
        .iter()
        .all(|v| v.is_finite() && (0.001..=10.).contains(v))
}
#[derive(Clone, Copy, Debug)]
struct CurtainArc {
    center: Point,
    radius: f64,
    start_angle: f64,
    sweep: f64,
}
impl CurtainArc {
    /// Position at arc-length `station` and lateral offset (positive to the
    /// left of travel). The strip remains radial around the arc centre.
    fn at(&self, station: f64, lateral: f64) -> Point {
        let sign = self.sweep.signum();
        let angle = self.start_angle + sign * station / self.radius;
        let radius = self.radius - sign * lateral;
        Point::new(
            self.center.x + radius * angle.cos(),
            self.center.y + radius * angle.sin(),
        )
    }
}
fn append(dst: &mut SurfaceMesh, src: &SurfaceMesh) {
    dst.triangles.extend_from_slice(&src.triangles);
    dst.edges.extend_from_slice(&src.edges);
}
fn prism(
    path: &[Point],
    bottom: f64,
    height: f64,
    clip: Option<&[Point]>,
    range: Option<(f64, f64)>,
) -> Result<SurfaceMesh, String> {
    crate::geometry_validation::validate_clip_context(clip, range)?;
    let mut coords = path.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>();
    coords.push(coords[0]);
    let polygon = geo::Polygon::new(geo::LineString::from(coords), vec![]);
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
        geo::MultiPolygon(vec![polygon]),
        (lo, hi),
        height,
        |_| bottom,
        clip,
        range,
    );
    if !mesh.triangles.is_empty() {
        crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?;
    }
    Ok(mesh)
}
impl CurtainWallComponent {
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
impl CurtainWallSnapshot {
    pub fn frame_count(&self) -> usize {
        self.components
            .iter()
            .filter(|c| c.material_role == MaterialRole::Frame)
            .count()
    }
    pub fn panel_count(&self) -> usize {
        self.components
            .iter()
            .filter(|c| c.material_role == MaterialRole::Glass)
            .count()
    }
    pub fn ray_hit(&self, origin: V, direction: V) -> Result<Option<f64>, String> {
        let length = direction.length();
        if !origin.is_finite() || !direction.is_finite() || !length.is_finite() || length <= 0. {
            return Err("Invalid curtain wall ray".into());
        }
        let direction = direction / length;
        Ok(self
            .mesh
            .triangles
            .iter()
            .filter_map(|t| crate::geometry::ray_triangle(origin, direction, t[0], t[1], t[2]))
            .min_by(f64::total_cmp))
    }
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        z_range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, String> {
        crate::geometry_validation::validate_clip_context(polygon, z_range)?;
        let mut mesh = SurfaceMesh::default();
        for part in &self.components {
            append(&mut mesh, &part.clipped(polygon, z_range)?);
        }
        Ok(mesh)
    }
}

impl CurtainWallSpec {
    fn span(&self) -> Result<(f64, Option<CurtainArc>), String> {
        if let Some(arc) = self.arc {
            if !arc.radius.is_finite() || arc.radius <= 0. {
                return Err("Curtain wall arc radius must be finite and positive".into());
            }
            let (center, sweep) = crate::geometry::arc_center_sweep(self.start, self.end, arc)
                .ok_or_else(|| "Curtain wall arc baseline is geometrically invalid".to_owned())?;
            let length = arc.radius * sweep.abs();
            if !length.is_finite() || length <= MIN_CLEAR_SIZE_M {
                return Err("Curtain wall arc baseline is degenerate".into());
            }
            let max_depth = self
                .boundary_frame
                .depth_m
                .max(self.mullion.depth_m)
                .max(self.transom.depth_m)
                .max(self.panel_thickness_m);
            if arc.radius <= max_depth * 0.5 {
                return Err(
                    "Curtain wall arc radius must exceed half the maximum frame depth".into(),
                );
            }
            let start_angle = (self.start.y - center.y).atan2(self.start.x - center.x);
            return Ok((
                length,
                Some(CurtainArc {
                    center,
                    radius: arc.radius,
                    start_angle,
                    sweep,
                }),
            ));
        }
        let length = self.start.distance(self.end);
        if !length.is_finite() || length <= MIN_CLEAR_SIZE_M {
            return Err("Curtain wall baseline is degenerate".into());
        }
        Ok((length, None))
    }

    /// Bounded input checks. Full component derivation is required at prepare.
    pub fn validate_input(&self) -> Result<(), String> {
        if !valid_point(self.start)
            || !valid_point(self.end)
            || !self.bottom_offset.is_finite()
            || self.bottom_offset.abs() >= WORLD_LIMIT_M
            || !self.height.is_finite()
            || !(0.01..=1000.).contains(&self.height)
        {
            return Err("Curtain wall endpoints/elevation must be finite inside model limits and height within 0.01..1000m".into());
        }
        if !(1..=MAX_DIVISIONS).contains(&self.column_count)
            || !(1..=MAX_DIVISIONS).contains(&self.row_count)
        {
            return Err("Curtain wall row/column counts must be within 1..64".into());
        }
        if ![self.boundary_frame, self.mullion, self.transom]
            .into_iter()
            .all(valid_section)
            || !self.panel_thickness_m.is_finite()
            || !(0.001..=1.).contains(&self.panel_thickness_m)
            || [self.boundary_frame, self.mullion, self.transom]
                .iter()
                .any(|s| self.panel_thickness_m > s.depth_m)
        {
            return Err("Frame width/depth must be 0.001..10m; glass must be 0.001..1m and fit all frame depths".into());
        }
        let columns = self.column_count as usize;
        let rows = self.row_count as usize;
        let boundary_components = if self.corner_mullion == CornerMullion::MiterGlass {
            2
        } else {
            4
        };
        if boundary_components + columns - 1 + rows - 1 + columns * rows > MAX_COMPONENTS {
            return Err("Curtain wall component budget exceeded".into());
        }
        let (length, _) = self.span()?;
        let horizontal_boundary = if self.corner_mullion == CornerMullion::MiterGlass {
            0.0
        } else {
            self.boundary_frame.width_m
        };
        for i in 0..self.column_count {
            let [a, b] = clear_interval(
                i,
                self.column_count,
                length,
                horizontal_boundary,
                self.mullion.width_m,
            );
            if b - a <= MIN_CLEAR_SIZE_M {
                return Err(
                    "Curtain wall grid has a nonpositive or submillimetre clear panel width".into(),
                );
            }
        }
        for i in 0..self.row_count {
            let [a, b] = clear_interval(
                i,
                self.row_count,
                self.height,
                self.boundary_frame.width_m,
                self.transom.width_m,
            );
            if b - a <= MIN_CLEAR_SIZE_M {
                return Err(
                    "Curtain wall grid has a nonpositive or submillimetre clear panel height"
                        .into(),
                );
            }
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot(0.).map(|_| ())
    }
    pub fn plan_length_m(&self) -> f64 {
        self.span()
            .map(|(length, _)| length)
            .unwrap_or_else(|_| self.start.distance(self.end))
    }
    pub fn snapshot(&self, story_elevation: f64) -> Result<CurtainWallSnapshot, String> {
        self.validate_input()?;
        let bottom = story_elevation + self.bottom_offset;
        if !story_elevation.is_finite()
            || !bottom.is_finite()
            || bottom.abs() >= WORLD_LIMIT_M
            || (bottom + self.height).abs() >= WORLD_LIMIT_M
        {
            return Err("Curtain wall world elevation exceeds model limits".into());
        }
        let (length, arc) = self.span()?;
        let (ux, uy) = if arc.is_none() {
            (
                (self.end.x - self.start.x) / length,
                (self.end.y - self.start.y) / length,
            )
        } else {
            (0., 0.)
        };
        let b = self.boundary_frame.width_m;
        let mut result = CurtainWallSnapshot {
            components: vec![],
            mesh: SurfaceMesh::default(),
            bounds: [V::splat(f64::INFINITY), V::splat(f64::NEG_INFINITY)],
            plan_paths: vec![],
            plan_triangles: vec![],
            length_m: length,
            gross_area_m2: length * self.height,
            panel_area_m2: 0.,
            material_volume_m3: None,
            frame_surface: self.frame_surface,
            panel_surface: self.panel_surface,
        };
        let mut add = |kind: ComponentKind, rect: [f64; 4], depth: f64| -> Result<(), String> {
            let [x0, z0, x1, z1] = rect;
            if !(x1 > x0 && z1 > z0) {
                return Err("Curtain wall component rectangle is empty".into());
            }
            let at = |x: f64, y: f64| match arc {
                Some(arc) => arc.at(x, y),
                None => Point::new(
                    self.start.x + ux * x - uy * y,
                    self.start.y + uy * x + ux * y,
                ),
            };
            let path = if let Some(arc) = arc {
                let total = ((arc.sweep.abs()
                    / crate::precision::GeometryContext::SAMPLING.polyline_arc_max_step_rad)
                    .ceil() as usize)
                    .max(2);
                let steps = (((x1 - x0) / length) * total as f64).ceil().max(1.) as usize;
                let mut path = Vec::with_capacity((steps + 1) * 2);
                for step in 0..=steps {
                    let x = x0 + (x1 - x0) * step as f64 / steps as f64;
                    path.push(at(x, -depth / 2.));
                }
                for step in (0..=steps).rev() {
                    let x = x0 + (x1 - x0) * step as f64 / steps as f64;
                    path.push(at(x, depth / 2.));
                }
                path
            } else {
                vec![
                    at(x0, -depth / 2.),
                    at(x1, -depth / 2.),
                    at(x1, depth / 2.),
                    at(x0, depth / 2.),
                ]
            };
            if path.iter().any(|p| !valid_point(*p)) {
                return Err("Curtain wall component extends beyond finite model bounds".into());
            }
            let mesh = prism(&path, bottom + z0, z1 - z0, None, None)?;
            if mesh.triangles.is_empty() {
                return Err("Curtain wall component failed to produce a closed solid".into());
            }
            if result.mesh.triangles.len() + mesh.triangles.len() > MAX_DERIVED_TRIANGLES {
                return Err("Curtain wall triangle budget exceeded".into());
            }
            let bounds = crate::derived_geometry::inspect_closed_surface(&mesh.triangles)?.bounds;
            if bounds
                .iter()
                .any(|p| !p.is_finite() || p.abs().max_element() >= WORLD_LIMIT_M)
            {
                return Err("Curtain wall derived solid exceeds model bounds".into());
            }
            let triangles = crate::geometry::triangulate_polygon(&path);
            let role = if matches!(kind, ComponentKind::Panel { .. }) {
                MaterialRole::Glass
            } else {
                MaterialRole::Frame
            };
            if role == MaterialRole::Glass {
                result.panel_area_m2 += (x1 - x0) * (z1 - z0);
            }
            result.bounds[0] = result.bounds[0].min(bounds[0]);
            result.bounds[1] = result.bounds[1].max(bounds[1]);
            result.plan_paths.push(path.clone());
            result.plan_triangles.extend_from_slice(&triangles);
            append(&mut result.mesh, &mesh);
            result.components.push(CurtainWallComponent {
                kind,
                material_role: role,
                mesh,
                bounds,
                plan_path: path,
                plan_triangles: triangles,
                local_rect_m: rect,
                depth_m: depth,
                bottom: bottom + z0,
                height: z1 - z0,
            });
            Ok(())
        };
        let mut boundary_parts = vec![
            (BoundarySide::Bottom, [0., 0., length, b]),
            (
                BoundarySide::Top,
                [0., self.height - b, length, self.height],
            ),
        ];
        if self.corner_mullion == CornerMullion::None {
            boundary_parts.push((BoundarySide::Start, [0., 0., b, self.height]));
            boundary_parts.push((BoundarySide::End, [length - b, 0., length, self.height]));
        }
        boundary_parts.sort_by_key(|(side, _)| match side {
            BoundarySide::Start => 0,
            BoundarySide::End => 1,
            BoundarySide::Bottom => 2,
            BoundarySide::Top => 3,
        });
        for (side, rect) in boundary_parts {
            add(
                ComponentKind::Boundary { side },
                rect,
                self.boundary_frame.depth_m,
            )?;
        }
        for index in 1..self.column_count {
            let x = length * f64::from(index) / f64::from(self.column_count);
            let w = self.mullion.width_m / 2.;
            add(
                ComponentKind::Mullion { index },
                [x - w, 0., x + w, self.height],
                self.mullion.depth_m,
            )?;
        }
        for index in 1..self.row_count {
            let z = self.height * f64::from(index) / f64::from(self.row_count);
            let w = self.transom.width_m / 2.;
            add(
                ComponentKind::Transom { index },
                [0., z - w, length, z + w],
                self.transom.depth_m,
            )?;
        }
        for column in 0..self.column_count {
            for row in 0..self.row_count {
                let horizontal_boundary = if self.corner_mullion == CornerMullion::MiterGlass {
                    0.0
                } else {
                    b
                };
                let [x0, x1] = clear_interval(
                    column,
                    self.column_count,
                    length,
                    horizontal_boundary,
                    self.mullion.width_m,
                );
                let [z0, z1] =
                    clear_interval(row, self.row_count, self.height, b, self.transom.width_m);
                add(
                    ComponentKind::Panel { column, row },
                    [x0, z0, x1, z1],
                    self.panel_thickness_m,
                )?;
            }
        }
        Ok(result)
    }
    pub fn translate_unchecked(&mut self, offset: Point) {
        self.start.x += offset.x;
        self.start.y += offset.y;
        self.end.x += offset.x;
        self.end.y += offset.y;
    }
    pub fn transform(
        &mut self,
        origin: Point,
        angle_degrees: f64,
        scale: f64,
        mirror: bool,
        offset: Point,
    ) -> Result<(), String> {
        if !valid_point(origin)
            || !valid_point(offset)
            || !angle_degrees.is_finite()
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("Invalid curtain wall similarity transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let at = |p: Point| {
            let x = (p.x - origin.x) * scale * if mirror { -1. } else { 1. };
            let y = (p.y - origin.y) * scale;
            Point::new(
                origin.x + x * cos - y * sin + offset.x,
                origin.y + x * sin + y * cos + offset.y,
            )
        };
        let mut next = self.clone();
        next.start = at(self.start);
        next.end = at(self.end);
        next.bottom_offset *= scale;
        next.height *= scale;
        for section in [
            &mut next.boundary_frame,
            &mut next.mullion,
            &mut next.transom,
        ] {
            section.width_m *= scale;
            section.depth_m *= scale;
        }
        next.panel_thickness_m *= scale;
        if let Some(arc) = next.arc.as_mut() {
            arc.radius *= scale;
            if mirror {
                arc.clockwise = !arc.clockwise;
            }
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}
fn clear_interval(index: u16, count: u16, size: f64, boundary: f64, interior: f64) -> [f64; 2] {
    [
        if index == 0 {
            boundary
        } else {
            size * f64::from(index) / f64::from(count) + interior / 2.
        },
        if index + 1 == count {
            size - boundary
        } else {
            size * f64::from(index + 1) / f64::from(count) - interior / 2.
        },
    ]
}
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedCurtainWall {
    pub identity: crate::derived_geometry::GeometryIdentity,
    pub geometry: CurtainWallSnapshot,
}

pub fn derive(
    project: &crate::model::Project,
    element: &crate::model::Element,
) -> Result<DerivedCurtainWall, crate::derived_geometry::GeometryDiagnostic> {
    let crate::model::Shape::CurtainWall { spec } = &element.shape else {
        return Err(crate::derived_geometry::GeometryDiagnostic::error(
            element.id,
            "NOT_A_CURTAIN_WALL",
            "shape",
            "Element is not a Curtain Wall",
        ));
    };
    let story_elevation = project.elevation(element.story);
    let geometry = spec.snapshot(story_elevation).map_err(|message| {
        crate::derived_geometry::GeometryDiagnostic::error(
            element.id,
            "INVALID_CURTAIN_WALL",
            "spec",
            message,
        )
    })?;
    let identity = crate::derived_geometry::identity(
        element.id,
        &element.shape,
        story_elevation,
        CURTAIN_WALL_DERIVATION_VERSION,
    )
    .map_err(|message| {
        crate::derived_geometry::GeometryDiagnostic::error(
            element.id,
            "CURTAIN_WALL_IDENTITY",
            "identity",
            message,
        )
    })?;
    Ok(DerivedCurtainWall { identity, geometry })
}

pub fn snapshot(
    spec: &CurtainWallSpec,
    story_elevation: f64,
) -> Result<CurtainWallSnapshot, String> {
    spec.snapshot(story_elevation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_curtain_wall_derives_exact_frames_mullions_transoms_and_glass_panels() {
        let spec = CurtainWallSpec::default();
        let snap = spec.snapshot(3.2).unwrap();
        // 4 boundary + 2 mullions + 1 transom = 7 frames; 3*2 = 6 glass panels.
        assert_eq!(snap.frame_count(), 7);
        assert_eq!(snap.panel_count(), 6);
        assert_eq!(snap.components.len(), 13);
        assert!((snap.length_m - 6.).abs() < 1e-12);
        assert!((snap.gross_area_m2 - 18.).abs() < 1e-12);
        assert_eq!(snap.material_volume_m3, None);
        // Clear widths: outer columns = 2.0 - 0.06 - 0.025 = 1.915, middle = 2.0 - 0.05 = 1.95
        // Clear heights: each row = 1.5 - 0.06 - 0.025 = 1.415
        let expected_glass = (1.915 * 2. + 1.95) * (1.415 * 2.);
        assert!((snap.panel_area_m2 - expected_glass).abs() < 1e-9);
        assert!((snap.bounds[0].z - 3.2).abs() < 1e-9);
        assert!((snap.bounds[1].z - 6.2).abs() < 1e-9);
    }

    #[test]
    fn rotated_curtain_wall_ray_hits_real_glass_and_frame_and_misses_outside() {
        let spec = CurtainWallSpec {
            start: Point::new(1., 2.),
            end: Point::new(1., 6.),
            bottom_offset: 0.5,
            height: 2.5,
            column_count: 2,
            row_count: 1,
            ..Default::default()
        };
        let snap = spec.snapshot(1.).unwrap();
        // Center of first glass panel is at y = 3.0, z = 1.0 + 0.5 + 1.25 = 2.75.
        let hit_glass = snap
            .ray_hit(V::new(0., 3., 2.75), V::new(1., 0., 0.))
            .unwrap();
        assert!(hit_glass.is_some());
        assert!((hit_glass.unwrap() - (1. - 0.003)).abs() < 1e-6);
        // Center mullion is at y = 4.0, depth 0.12 => front face at x = 1.0 - 0.06.
        let hit_mullion = snap
            .ray_hit(V::new(0., 4., 2.75), V::new(1., 0., 0.))
            .unwrap();
        assert!(hit_mullion.is_some());
        assert!((hit_mullion.unwrap() - (1. - 0.06)).abs() < 1e-6);
        // Above curtain wall misses.
        assert_eq!(
            snap.ray_hit(V::new(0., 3., 4.5), V::new(1., 0., 0.))
                .unwrap(),
            None
        );
        // Invalid zero direction errors rather than silently returning None.
        assert!(snap.ray_hit(V::ZERO, V::ZERO).is_err());
    }

    #[test]
    fn miter_glass_corner_mullion_removes_end_posts_and_extends_edge_glazing() {
        let legacy = CurtainWallSpec::default();
        let legacy_snap = legacy.snapshot(0.).unwrap();
        assert_eq!(legacy_snap.frame_count(), 7);
        assert!(legacy_snap.components.iter().any(|c| matches!(
            c.kind,
            ComponentKind::Boundary {
                side: BoundarySide::Start | BoundarySide::End
            }
        )));
        let mut miter = CurtainWallSpec::default();
        miter.corner_mullion = CornerMullion::MiterGlass;
        let snap = miter.snapshot(0.).unwrap();
        assert_eq!(snap.frame_count(), 5);
        assert_eq!(snap.panel_count(), 6);
        assert!(snap.components.iter().all(|c| !matches!(
            c.kind,
            ComponentKind::Boundary {
                side: BoundarySide::Start | BoundarySide::End
            }
        )));
        // End panels run to the mitered seam instead of stopping at end posts.
        assert!(snap.panel_area_m2 > legacy_snap.panel_area_m2);
        let end_panel = snap
            .components
            .iter()
            .find(|c| matches!(c.kind, ComponentKind::Panel { column: 0, row: 0 }))
            .unwrap();
        assert_eq!(end_panel.local_rect_m[0], 0.0);
        let last_panel = snap
            .components
            .iter()
            .find(|c| matches!(c.kind, ComponentKind::Panel { row: 0, .. } if c.local_rect_m[2] > 5.99))
            .unwrap();
        assert!((last_panel.local_rect_m[2] - 6.0).abs() < 1e-9);
        let value = serde_json::to_value(&miter).unwrap();
        assert_eq!(value["corner_mullion"], "miter_glass");
        let round: CurtainWallSpec = serde_json::from_value(value).unwrap();
        assert_eq!(round, miter);
        let legacy_value = serde_json::to_value(&legacy).unwrap();
        assert!(legacy_value.get("corner_mullion").is_none());
        let round_legacy: CurtainWallSpec = serde_json::from_value(legacy_value).unwrap();
        assert_eq!(round_legacy.corner_mullion, CornerMullion::None);
    }

    #[test]
    fn curtain_wall_per_component_clip_and_invalid_inputs() {
        let spec = CurtainWallSpec::default();
        let snap = spec.snapshot(0.).unwrap();
        let clipped = snap.clipped(None, Some((0.5, 2.5))).unwrap();
        assert!(!clipped.triangles.is_empty());
        for tri in &clipped.triangles {
            for v in tri {
                assert!(v.z >= 0.5 - 1e-9 && v.z <= 2.5 + 1e-9);
            }
        }
        // Glass thicker than frame depth rejects.
        let mut thick_glass = spec.clone();
        thick_glass.panel_thickness_m = 0.2;
        assert!(thick_glass.validate().is_err());
        // Too many divisions for tiny baseline rejects clear panel width <= 1mm.
        let mut squeezed = spec.clone();
        squeezed.end = Point::new(0.1, 0.);
        assert!(squeezed.validate().is_err());
        // Component budget overflow (32*32 = 1024 panels + frames > 1024) rejects.
        let mut huge = spec;
        huge.column_count = 32;
        huge.row_count = 32;
        huge.end = Point::new(64., 0.);
        huge.height = 64.;
        assert!(huge.validate().is_err());
    }
}

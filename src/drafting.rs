//! Authoritative native 2D drafting parameters. Imported CAD is adapted here;
//! snapshots are derived display/query data, never another editable project.
use crate::{
    derived_geometry::{self, GeometryDiagnostic, GeometryIdentity},
    geometry,
    model::{ArcSegment, Element, Point, Project, Shape},
};
use geo::{Area, TriangulateEarcut, Validation};
use glam::DVec3;
use serde::{Deserialize, Serialize};

pub const DRAFTING_DERIVATION_VERSION: u32 = 4;
pub const MINIMUM_EDGE_M: f64 = 1e-8;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DraftingSpec {
    pub geometry: DraftingGeometry,
    #[serde(default)]
    pub style: DraftingStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_identity: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DraftingGeometry {
    GridElement {
        spec: crate::grid_element::GridElementSpec,
    },
    Spline {
        spec: crate::spline::SplineSpec,
    },
    Annotation {
        spec: crate::annotation::AnnotationSpec,
    },
    Path {
        points: Vec<Point>,
        #[serde(default)]
        arcs: Vec<Option<ArcSegment>>,
    },
    Text {
        position: Point,
        text: String,
        height: f64,
        angle_degrees: f64,
        width_factor: f64,
    },
    Fill {
        rings: Vec<Vec<Point>>,
    },
    Point {
        position: Point,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DraftingStyle {
    pub line_rgb: [u8; 3],
    pub line_width_mm: f64,
    pub fill_rgb: Option<[u8; 3]>,
}
impl Default for DraftingStyle {
    fn default() -> Self {
        Self {
            line_rgb: [40; 3],
            line_width_mm: 0.13,
            fill_rgb: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct DraftingSnapshot {
    pub spline_length_error_bound_m: Option<f64>,
    pub text_runs: Vec<crate::annotation::TextRun>,
    /// Separate selectable text layout quads, never filled geometry.
    pub text_bounds: Vec<Vec<Point>>,
    pub annotation_measurement: Option<crate::annotation::AnnotationMeasurement>,
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_outline: Vec<Point>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub bounds: [DVec3; 2],
    pub edit_nodes: Vec<Point>,
    pub length_m: f64,
    pub area_m2: f64,
    /// Text uses a stable conservative layout box, not recovered CAD font metrics.
    pub approximate_text_bounds: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedDrafting {
    pub identity: GeometryIdentity,
    pub geometry: DraftingSnapshot,
}
fn point_valid(p: Point) -> bool {
    p.finite() && p.x.abs() <= 1e12 && p.y.abs() <= 1e12
}
fn closed_ring(r: &[Point]) -> Vec<Point> {
    let mut p = r.to_vec();
    if p.first() != p.last()
        && let Some(q) = p.first().copied()
    {
        p.push(q);
    }
    p
}
impl DraftingSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot(0.).map(|_| ())
    }
    pub fn path(&self) -> Option<(&[Point], &[Option<ArcSegment>])> {
        match &self.geometry {
            DraftingGeometry::Path { points, arcs } => Some((points, arcs)),
            _ => None,
        }
    }
    /// Model-command candidates are validated after all typed mutations. Keep
    /// their invalid coordinates visible to that validator, rather than silently
    /// swallowing an out-of-range translation in the legacy infallible adapter.
    pub(crate) fn translate_unchecked(&mut self, offset: Point) {
        let f = |p: &mut Point| {
            p.x += offset.x;
            p.y += offset.y;
        };
        match &mut self.geometry {
            DraftingGeometry::GridElement { spec } => spec.translate_unchecked(offset),
            DraftingGeometry::Spline { spec } => spec.translate_unchecked(offset),
            DraftingGeometry::Annotation { spec } => spec.translate_unchecked(offset),
            DraftingGeometry::Path { points, .. } => {
                for p in points {
                    f(p);
                }
            }
            DraftingGeometry::Fill { rings } => {
                for p in rings.iter_mut().flatten() {
                    f(p);
                }
            }
            DraftingGeometry::Text { position, .. } | DraftingGeometry::Point { position } => {
                f(position)
            }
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
        if !point_valid(origin)
            || !point_valid(offset)
            || !angle_degrees.is_finite()
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("Invalid drafting transform".into());
        }
        let (sin, cos) = angle_degrees.to_radians().sin_cos();
        let f = |p: Point| {
            let x = (p.x - origin.x) * scale * if mirror { -1. } else { 1. };
            let y = (p.y - origin.y) * scale;
            Point::new(
                origin.x + x * cos - y * sin + offset.x,
                origin.y + x * sin + y * cos + offset.y,
            )
        };
        let mut candidate = self.clone();
        match &mut candidate.geometry {
            DraftingGeometry::GridElement { spec } => {
                spec.transform(origin, angle_degrees, scale, mirror, offset)?
            }
            DraftingGeometry::Spline { spec } => {
                spec.transform(origin, angle_degrees, scale, mirror, offset)?
            }
            DraftingGeometry::Annotation { spec } => {
                spec.transform(origin, angle_degrees, scale, mirror, offset)?
            }
            DraftingGeometry::Path { points, arcs } => {
                for p in points {
                    *p = f(*p);
                }
                for arc in arcs.iter_mut().flatten() {
                    arc.radius *= scale;
                    if mirror {
                        arc.clockwise = !arc.clockwise;
                    }
                }
            }
            DraftingGeometry::Fill { rings } => {
                for p in rings.iter_mut().flatten() {
                    *p = f(*p);
                }
            }
            DraftingGeometry::Point { position } => *position = f(*position),
            DraftingGeometry::Text {
                position,
                height,
                angle_degrees: angle,
                ..
            } => {
                *position = f(*position);
                *height *= scale;
                // Native text remains readable after reflection, retaining its anchor.
                *angle =
                    (if mirror { 180. - *angle } else { *angle } + angle_degrees).rem_euclid(360.);
            }
        }
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }
    /// Offset through the same connected-path kernel in a local similarity frame.
    pub fn offset_path(&self, distance: f64) -> Result<Self, String> {
        self.validate()?;
        if !distance.is_finite() {
            return Err("Invalid drafting offset".into());
        }
        if distance == 0. {
            return Ok(self.clone());
        }
        let (points, arcs) = self
            .path()
            .ok_or("Selected drafting primitive is not a path")?;
        let anchor = points[0];
        let factor =
            crate::precision::GeometryContext::CONSTRUCTION.minimum_edge_m / MINIMUM_EDGE_M;
        let local: Vec<_> = points
            .iter()
            .map(|p| Point::new((p.x - anchor.x) * factor, (p.y - anchor.y) * factor))
            .collect();
        let local_arcs: Vec<_> = arcs
            .iter()
            .map(|a| {
                a.map(|mut a| {
                    a.radius *= factor;
                    a
                })
            })
            .collect();
        let (points, arcs) =
            geometry::offset_polyline_with_arcs(&local, &local_arcs, distance * factor)
                .ok_or("Invalid drafting offset")?;
        let mut candidate = self.clone();
        candidate.geometry = DraftingGeometry::Path {
            points: points
                .into_iter()
                .map(|p| Point::new(anchor.x + p.x / factor, anchor.y + p.y / factor))
                .collect(),
            arcs: arcs
                .into_iter()
                .map(|a| {
                    a.map(|mut a| {
                        a.radius /= factor;
                        a
                    })
                })
                .collect(),
        };
        candidate.validate()?;
        Ok(candidate)
    }
    pub fn snapshot(&self, base: f64) -> Result<DraftingSnapshot, String> {
        if matches!(
            self.geometry,
            DraftingGeometry::Annotation { .. }
                | DraftingGeometry::Spline { .. }
                | DraftingGeometry::GridElement { .. }
        ) && self.style.fill_rgb.is_some()
        {
            return Err("Annotations and splines do not support fill colours".into());
        }
        if !base.is_finite()
            || !self.style.line_width_mm.is_finite()
            || !(0.0..=100.).contains(&self.style.line_width_mm)
        {
            return Err("Invalid drafting style or elevation".into());
        }
        if self
            .source_identity
            .as_ref()
            .is_some_and(|s| s.len() > 4096)
        {
            return Err("Drafting source identity is too long".into());
        }
        let mut triangles = Vec::new();
        let mut length = 0.;
        let mut area = 0.;
        let mut approximate = false;
        let mut text_runs = Vec::new();
        let mut text_bounds = Vec::new();
        let mut annotation_measurement = None;
        let mut spline_length_error_bound_m = None;
        let (paths, nodes, bounds) = match &self.geometry {
            DraftingGeometry::GridElement { spec } => {
                let g = spec.snapshot()?;
                length = g.baseline_length_m;
                let mut all_points = vec![g.bounds[0], g.bounds[1]];
                for run in g.text_runs {
                    let text = DraftingSpec {
                        geometry: DraftingGeometry::Text {
                            position: Point::default(),
                            text: run.text.clone(),
                            height: run.height,
                            angle_degrees: 0.,
                            width_factor: 1.,
                        },
                        style: self.style.clone(),
                        source_identity: None,
                    }
                    .snapshot(base)?;
                    for mut quad in text.text_bounds {
                        let (lo, hi) = crate::slab_geometry::bounds(&quad);
                        let center = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
                        for p in &mut quad {
                            p.x += run.center.x - center.x;
                            p.y += run.center.y - center.y;
                        }
                        all_points.extend(quad.iter().copied());
                        text_bounds.push(quad);
                    }
                    text_runs.push(crate::annotation::TextRun {
                        position: run.center,
                        text: run.text,
                        height: run.height,
                        angle_degrees: 0.,
                        width_factor: 1.,
                        anchor: crate::annotation::TextAnchor::Center,
                    });
                }
                approximate = !text_runs.is_empty();
                if all_points
                    .iter()
                    .any(|p| !p.finite() || p.x.abs() >= 100_000. || p.y.abs() >= 100_000.)
                {
                    return Err("Grid element labels exceed the model coordinate range".into());
                }
                (g.plan_paths, g.edit_nodes, plan_bounds(&all_points, base)?)
            }
            DraftingGeometry::Spline { spec } => {
                let g = spec.snapshot()?;
                length = g.length_m;
                spline_length_error_bound_m = Some(g.length_error_bound_m);
                let [lo, hi] = g.bounds;
                (
                    vec![g.plan_path],
                    g.edit_nodes,
                    [DVec3::new(lo.x, lo.y, base), DVec3::new(hi.x, hi.y, base)],
                )
            }
            DraftingGeometry::Annotation { spec } => {
                let g = spec.derive()?;
                let mut all_points: Vec<Point> = g.plan_paths.iter().flatten().copied().collect();
                for run in &g.text_runs {
                    let text = DraftingSpec {
                        geometry: DraftingGeometry::Text {
                            position: run.position,
                            text: run.text.clone(),
                            height: run.height,
                            angle_degrees: run.angle_degrees,
                            width_factor: run.width_factor,
                        },
                        style: self.style.clone(),
                        source_identity: None,
                    }
                    .snapshot(base)?;
                    for bounds in text.text_bounds {
                        all_points.extend(bounds.iter().copied());
                        text_bounds.push(bounds);
                    }
                }
                text_runs = g.text_runs;
                approximate = !text_runs.is_empty();
                annotation_measurement = g.measurement;
                let bounds = plan_bounds(&all_points, base)?;
                (g.plan_paths, g.edit_nodes, bounds)
            }
            DraftingGeometry::Path { points, arcs } => {
                if points.iter().any(|p| !point_valid(*p)) {
                    return Err("Invalid drafting path coordinates".into());
                }
                let g = crate::polyline_geometry::drafting_snapshot(points, arcs, base)?;
                length = g.length_m;
                (vec![g.plan_path], points.clone(), g.bounds)
            }
            DraftingGeometry::Text {
                position,
                text,
                height,
                angle_degrees,
                width_factor,
            } => {
                if !point_valid(*position)
                    || text.is_empty()
                    || text.len() > 131072
                    || !height.is_finite()
                    || !(MINIMUM_EDGE_M..=1e6).contains(height)
                    || !angle_degrees.is_finite()
                    || !width_factor.is_finite()
                    || !(1e-4..=1e4).contains(width_factor)
                {
                    return Err("Invalid drafting text parameters".into());
                }
                let lines: Vec<_> = text.lines().collect();
                let width = height
                    * width_factor
                    * (lines
                        .iter()
                        .map(|s| s.chars().count())
                        .max()
                        .unwrap_or(1)
                        .max(1) as f64);
                let depth = height * (lines.len().max(1) as f64) * 1.25;
                let (sin, cos) = angle_degrees.to_radians().sin_cos();
                let p = vec![(0., 0.), (width, 0.), (width, depth), (0., depth)]
                    .into_iter()
                    .map(|(x, y)| {
                        Point::new(
                            position.x + x * cos - y * sin,
                            position.y + x * sin + y * cos,
                        )
                    })
                    .collect::<Vec<_>>();
                approximate = true;
                text_runs.push(crate::annotation::TextRun {
                    anchor: crate::annotation::TextAnchor::LeftBottom,
                    position: *position,
                    text: text.clone(),
                    height: *height,
                    angle_degrees: *angle_degrees,
                    width_factor: *width_factor,
                });
                text_bounds.push(p.clone());
                let bounds = plan_bounds(&p, base)?;
                (vec![closed_ring(&p)], vec![*position], bounds)
            }
            DraftingGeometry::Point { position } => {
                if !point_valid(*position) {
                    return Err("Invalid drafting point".into());
                }
                (
                    vec![vec![*position]],
                    vec![*position],
                    [DVec3::new(position.x, position.y, base); 2],
                )
            }
            DraftingGeometry::Fill { rings } => {
                if rings.is_empty()
                    || rings.len() > 10000
                    || rings.iter().map(Vec::len).sum::<usize>() > 100000
                {
                    return Err("Drafting fill requires bounded outer and hole rings".into());
                }
                let paths: Vec<_> = rings.iter().map(|r| closed_ring(r)).collect();
                if paths.iter().any(|r| {
                    r.len() < 4
                        || r.iter().any(|p| !point_valid(*p))
                        || r.windows(2).any(|w| w[0].distance(w[1]) < MINIMUM_EDGE_M)
                }) {
                    return Err("Invalid drafting fill ring".into());
                }
                let line = |r: &Vec<Point>| {
                    geo::LineString::from(r.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>())
                };
                let polygon =
                    geo::Polygon::new(line(&paths[0]), paths.iter().skip(1).map(line).collect());
                if !polygon.is_valid() || polygon.unsigned_area() <= MINIMUM_EDGE_M.powi(2) {
                    return Err("Drafting fill rings overlap, cross or have invalid holes".into());
                }
                area = polygon.unsigned_area();
                triangles = polygon
                    .earcut_triangles()
                    .into_iter()
                    .map(|t| t.to_array().map(|p| Point::new(p.x, p.y)))
                    .collect();
                if triangles.is_empty() {
                    return Err("Drafting fill triangulation failed".into());
                }
                length = paths
                    .iter()
                    .flat_map(|r| r.windows(2))
                    .map(|w| w[0].distance(w[1]))
                    .sum();
                let nodes = rings.iter().flatten().copied().collect::<Vec<_>>();
                let bounds = plan_bounds(&nodes, base)?;
                (paths, nodes, bounds)
            }
        };
        if !length.is_finite() || !area.is_finite() {
            return Err("Drafting derived measure overflow".into());
        }
        Ok(DraftingSnapshot {
            spline_length_error_bound_m,
            text_runs,
            text_bounds,
            annotation_measurement,
            plan_outline: paths.first().cloned().unwrap_or_default(),
            plan_paths: paths,
            plan_triangles: triangles,
            bounds,
            edit_nodes: nodes,
            length_m: length,
            area_m2: area,
            approximate_text_bounds: approximate,
        })
    }
}
fn plan_bounds(points: &[Point], base: f64) -> Result<[DVec3; 2], String> {
    if points.is_empty() || points.iter().any(|p| !point_valid(*p)) {
        return Err("Invalid drafting derived bounds".into());
    }
    let (lo, hi) = crate::slab_geometry::bounds(points);
    Ok([DVec3::new(lo.x, lo.y, base), DVec3::new(hi.x, hi.y, base)])
}
impl DraftingSnapshot {
    pub fn hit(&self, point: Point, tolerance: f64) -> bool {
        self.plan_triangles
            .iter()
            .any(|t| geometry::contains(point, t))
            || self.plan_paths.iter().any(|p| {
                p.windows(2)
                    .any(|w| geometry::segment_distance(point, w[0], w[1]) <= tolerance)
            })
            || self.spline_length_error_bound_m.is_none()
                && self
                    .edit_nodes
                    .iter()
                    .any(|p| p.distance(point) <= tolerance)
            || self
                .text_bounds
                .iter()
                .any(|bounds| geometry::contains(point, bounds))
    }
    pub fn intersects_polygon(&self, polygon: &[Point]) -> bool {
        geometry::triangles_intersect_polygon(&self.plan_triangles, polygon)
            || self.text_bounds.iter().any(|bounds| {
                geometry::triangles_intersect_polygon(
                    &[
                        [bounds[0], bounds[1], bounds[2]],
                        [bounds[0], bounds[2], bounds[3]],
                    ],
                    polygon,
                )
            })
            || self.plan_paths.iter().any(|p| {
                p.iter().any(|q| geometry::contains(*q, polygon))
                    || p.windows(2).any(|w| {
                        (0..polygon.len()).any(|i| {
                            geometry::segments_intersect(
                                w[0],
                                w[1],
                                polygon[i],
                                polygon[(i + 1) % polygon.len()],
                            )
                        })
                    })
            })
    }
    pub fn fully_inside_polygon(&self, polygon: &[Point]) -> bool {
        self.plan_paths
            .iter()
            .all(|p| geometry::path_fully_inside_polygon(p, false, polygon))
            && self
                .text_bounds
                .iter()
                .all(|p| geometry::path_fully_inside_polygon(p, true, polygon))
    }
}
pub fn derive(project: &Project, element: &Element) -> Result<DerivedDrafting, GeometryDiagnostic> {
    let fail =
        |m| GeometryDiagnostic::error(element.id, "INVALID_DRAFTING_GEOMETRY", "drafting", m);
    let Shape::Drafting { spec } = &element.shape else {
        return Err(fail("Element is not a native drafting primitive".into()));
    };
    let base = project
        .stories
        .iter()
        .find(|s| s.id == element.story)
        .ok_or_else(|| fail("Drafting story does not exist".into()))?
        .elevation;
    // Associative dimensions resolve their wall anchors live; missing hosts
    // surface as diagnostics, never silent stale values.
    let resolved;
    let spec: &DraftingSpec = match &spec.geometry {
        DraftingGeometry::Annotation { spec: annotation } => {
            let view = crate::annotation::associative_view(project, annotation).map_err(fail)?;
            resolved = DraftingSpec {
                geometry: DraftingGeometry::Annotation { spec: view },
                style: spec.style.clone(),
                source_identity: spec.source_identity.clone(),
            };
            &resolved
        }
        _ => spec,
    };
    let geometry = spec.snapshot(base).map_err(fail)?;
    let identity = derived_geometry::identity(element.id, spec, base, DRAFTING_DERIVATION_VERSION)
        .map_err(fail)?;
    Ok(DerivedDrafting { identity, geometry })
}

/// Shared adapter for existing native Polyline and imported native drafting paths.
pub fn path_parts(shape: &Shape) -> Option<(&[Point], &[Option<ArcSegment>])> {
    match shape {
        Shape::Polyline { points, arcs } => Some((points, arcs)),
        Shape::Drafting { spec } => spec.path(),
        _ => None,
    }
}
/// Same exact curve kernel, with the selected object's established minimum.
pub fn path_geometry(
    shape: &Shape,
    base: f64,
) -> Result<crate::polyline_geometry::PolylineSnapshot, String> {
    let (points, arcs) = path_parts(shape).ok_or("Element is not a drafting path")?;
    if matches!(shape, Shape::Drafting { .. }) {
        crate::polyline_geometry::drafting_snapshot(points, arcs, base)
    } else {
        crate::polyline_geometry::snapshot(points, arcs, base)
    }
}

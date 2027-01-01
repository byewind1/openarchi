//! Source-native CAD visibility boundaries. Persistent curves are never tessellated.
//! Rendering, snapping, 3D display and explode consume the same analytic geometry.
use crate::{
    cad_reference::Transform,
    model::{ArcSegment, Element, Material, Point, Shape, SlabContour},
    polyline_geometry::{self, CurveSegment},
    slab_geometry::{self, SlabChange},
};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CadFrame {
    /// Closed ring, including an exact repeated first/last node, in source units.
    pub points: Vec<Point>,
    #[serde(default)]
    pub arcs: Vec<Option<ArcSegment>>,
}
#[derive(Clone, Debug)]
pub struct CadFrameGeometry {
    pub bounds: [f64; 4],
    /// Display only. Use display_path_with_error for a particular zoom level.
    pub display_path: Vec<Point>,
    pub segments: Vec<CurveSegment>,
    tolerance: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ClippedEdge {
    pub start: Point,
    pub end: Point,
    pub arc: Option<ArcSegment>,
}
fn cross(a: Point, b: Point) -> f64 {
    a.x * b.y - a.y * b.x
}
fn sub(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}
fn dot(a: Point, b: Point) -> f64 {
    a.x * b.x + a.y * b.y
}
fn lerp(a: Point, b: Point, t: f64) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}
fn curve(start: Point, end: Point, arc: Option<ArcSegment>) -> Result<CurveSegment, String> {
    Ok(polyline_geometry::snapshot_with_minimum(
        &[start, end],
        &[arc],
        0.,
        start.distance(end).min(1e-8) * 0.5,
    )?
    .segments
    .remove(0))
}
fn at(s: &CurveSegment, t: f64) -> Point {
    let [a, b] = s.endpoints();
    if t <= 0. {
        return a;
    }
    if t >= 1. {
        return b;
    }
    match s {
        CurveSegment::Line { .. } => lerp(a, b, t),
        CurveSegment::Arc {
            center,
            parameters,
            sweep_rad,
            ..
        } => {
            let angle = (a.y - center.y).atan2(a.x - center.x) + sweep_rad * t;
            Point::new(
                center.x + parameters.radius * angle.cos(),
                center.y + parameters.radius * angle.sin(),
            )
        }
    }
}
fn parameter(s: &CurveSegment, p: Point, tol: f64) -> Option<f64> {
    let [a, b] = s.endpoints();
    match s {
        CurveSegment::Line { .. } => {
            let d = sub(b, a);
            let l2 = dot(d, d);
            if l2 == 0. {
                return None;
            }
            let t = dot(sub(p, a), d) / l2;
            (t >= -tol / l2.sqrt() && t <= 1. + tol / l2.sqrt() && p.distance(lerp(a, b, t)) <= tol)
                .then_some(t.clamp(0., 1.))
        }
        CurveSegment::Arc {
            center,
            parameters,
            sweep_rad,
            ..
        } => {
            if (p.distance(*center) - parameters.radius).abs() > tol {
                return None;
            }
            let start = (a.y - center.y).atan2(a.x - center.x);
            let angle = (p.y - center.y).atan2(p.x - center.x);
            let mut delta = if *sweep_rad > 0. {
                (angle - start).rem_euclid(TAU)
            } else {
                (start - angle).rem_euclid(TAU)
            };
            let angular = tol / parameters.radius;
            if TAU - delta <= angular {
                delta = 0.;
            }
            (delta <= sweep_rad.abs() + angular).then_some((delta / sweep_rad.abs()).clamp(0., 1.))
        }
    }
}
/// Analytic segment intersections, including overlap end points.
fn intersections(a: &CurveSegment, b: &CurveSegment, tol: f64) -> Vec<Point> {
    let [p, q] = a.endpoints();
    let [r, s] = b.endpoints();
    let mut out = Vec::new();
    match (a, b) {
        (CurveSegment::Line { .. }, CurveSegment::Line { .. }) => {
            let u = sub(q, p);
            let v = sub(s, r);
            let d = cross(u, v);
            if d.abs() > f64::EPSILON * 32. * dot(u, u).sqrt() * dot(v, v).sqrt() {
                let t = cross(sub(r, p), v) / d;
                let k = cross(sub(r, p), u) / d;
                let e = tol / p.distance(q).min(r.distance(s));
                if t >= -e && t <= 1. + e && k >= -e && k <= 1. + e {
                    out.push(lerp(p, q, t.clamp(0., 1.)));
                }
            } else {
                for x in [p, q, r, s] {
                    if parameter(a, x, tol).is_some() && parameter(b, x, tol).is_some() {
                        out.push(x);
                    }
                }
            }
        }
        (
            CurveSegment::Line { .. },
            CurveSegment::Arc {
                center, parameters, ..
            },
        ) => {
            let d = sub(q, p);
            let l2 = dot(d, d);
            let t = dot(sub(*center, p), d) / l2;
            let foot = lerp(p, q, t);
            let h2 = parameters.radius.powi(2) - dot(sub(foot, *center), sub(foot, *center));
            if h2 >= -tol * (2. * parameters.radius + tol) {
                let dt = (h2.max(0.) / l2).sqrt();
                for k in [t - dt, t + dt] {
                    let x = lerp(p, q, k);
                    if parameter(a, x, tol).is_some() && parameter(b, x, tol).is_some() {
                        out.push(x);
                    }
                }
            }
        }
        (CurveSegment::Arc { .. }, CurveSegment::Line { .. }) => return intersections(b, a, tol),
        (
            CurveSegment::Arc {
                center: c,
                parameters: pa,
                ..
            },
            CurveSegment::Arc {
                center: d,
                parameters: pb,
                ..
            },
        ) => {
            let dist = c.distance(*d);
            let ra = pa.radius;
            let rb = pb.radius;
            if dist <= tol && (ra - rb).abs() <= tol {
                for x in [p, q, r, s] {
                    if parameter(a, x, tol).is_some() && parameter(b, x, tol).is_some() {
                        out.push(x);
                    }
                }
            } else if dist > tol && dist <= ra + rb + tol && dist >= (ra - rb).abs() - tol {
                let x = (ra * ra - rb * rb + dist * dist) / (2. * dist);
                let h2 = ra * ra - x * x;
                if h2 >= -tol * (2. * ra + tol) {
                    let u = Point::new((d.x - c.x) / dist, (d.y - c.y) / dist);
                    let h = h2.max(0.).sqrt();
                    for sign in [-1., 1.] {
                        let v = Point::new(
                            c.x + u.x * x - sign * u.y * h,
                            c.y + u.y * x + sign * u.x * h,
                        );
                        if parameter(a, v, tol).is_some() && parameter(b, v, tol).is_some() {
                            out.push(v);
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    out.dedup_by(|a, b| a.distance(*b) <= tol);
    out
}
impl CadFrame {
    pub fn rectangle(bounds: [f64; 4]) -> Self {
        let [x, y, xx, yy] = bounds;
        Self {
            points: vec![
                Point::new(x, y),
                Point::new(xx, y),
                Point::new(xx, yy),
                Point::new(x, yy),
                Point::new(x, y),
            ],
            arcs: vec![],
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        self.geometry().map(|_| ())
    }
    pub fn geometry(&self) -> Result<CadFrameGeometry, String> {
        if self.points.len() < 3
            || self.points.len() > 10000
            || self.points.first() != self.points.last()
            || self
                .points
                .iter()
                .any(|p| !p.finite() || p.x.abs() > 1e12 || p.y.abs() > 1e12)
        {
            return Err("CAD frame requires a finite closed contour".into());
        }
        let minimum = self
            .points
            .windows(2)
            .map(|p| p[0].distance(p[1]))
            .fold(f64::INFINITY, f64::min)
            .min(1e-8)
            * 0.5;
        let snapshot =
            polyline_geometry::snapshot_with_minimum(&self.points, &self.arcs, 0., minimum)?;
        let scale = self
            .points
            .iter()
            .map(|p| p.x.abs().max(p.y.abs()))
            .fold(1., f64::max);
        let tolerance = (scale * f64::EPSILON * 8.).max(1e-14);
        let mut g = CadFrameGeometry {
            bounds: [
                snapshot.bounds[0].x,
                snapshot.bounds[0].y,
                snapshot.bounds[1].x,
                snapshot.bounds[1].y,
            ],
            display_path: vec![],
            segments: snapshot.segments,
            tolerance,
        };
        // Area uses a local origin, avoiding cancellation for georeferenced CAD.
        let origin = self.points[0];
        let mut twice_area = 0.;
        for s in &g.segments {
            let [a, b] = s.endpoints();
            let a = sub(a, origin);
            let b = sub(b, origin);
            twice_area += match s {
                CurveSegment::Line { .. } => cross(a, b),
                CurveSegment::Arc {
                    center,
                    parameters,
                    sweep_rad,
                    ..
                } => {
                    let c = sub(*center, origin);
                    let t0 = (a.y - c.y).atan2(a.x - c.x);
                    let t1 = t0 + sweep_rad;
                    parameters.radius * (c.x * (t1.sin() - t0.sin()) + c.y * (t0.cos() - t1.cos()))
                        + parameters.radius.powi(2) * sweep_rad
                }
            };
        }
        if !twice_area.is_finite() || twice_area.abs() <= tolerance * tolerance {
            return Err("CAD frame has no enclosed area".into());
        }
        // Spatial index avoids quadratic work for ordinary large CAD boundaries.
        use rstar::{
            AABB, RTree,
            primitives::{GeomWithData, Rectangle},
        };
        let envelopes: Vec<_> = g
            .segments
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let b = segment_bounds(s);
                GeomWithData::new(
                    Rectangle::from_corners(
                        [b[0] - tolerance, b[1] - tolerance],
                        [b[2] + tolerance, b[3] + tolerance],
                    ),
                    i,
                )
            })
            .collect();
        let tree = RTree::bulk_load(envelopes);
        let n = g.segments.len();
        for i in 0..n {
            let a = &g.segments[i];
            let bounds = segment_bounds(a);
            let envelope = AABB::from_corners(
                [bounds[0] - tolerance, bounds[1] - tolerance],
                [bounds[2] + tolerance, bounds[3] + tolerance],
            );
            for entry in tree.locate_in_envelope_intersecting(&envelope) {
                let j = entry.data;
                if j <= i {
                    continue;
                }
                let b = &g.segments[j];
                let adjacent = j == i + 1 || (i == 0 && j == n - 1);
                let allowed = if j == i + 1 {
                    a.endpoints()[1]
                } else {
                    a.endpoints()[0]
                };
                if intersections(a, b, tolerance).iter().any(|p| {
                    !adjacent
                        || (p.distance(allowed) > tolerance
                            && !(n == 2
                                && a.endpoints().iter().any(|q| p.distance(*q) <= tolerance)))
                }) || coincident_overlap(a, b, tolerance)
                {
                    return Err("CAD frame crosses or overlaps itself".into());
                }
            }
        }
        g.display_path = g.display_path_with_error(
            ((g.bounds[2] - g.bounds[0]).max(g.bounds[3] - g.bounds[1])) / 2048.,
        );
        Ok(g)
    }
    /// Pure adapter to the existing shared contour editor. A temporary value is
    /// never added to the project, and no second editing/history path is created.
    pub fn edited(
        &self,
        index: usize,
        change: &SlabChange,
        anchor: Point,
        current: Point,
    ) -> Result<Self, String> {
        self.validate()?;
        if matches!(change, SlabChange::SetEdge { .. } | SlabChange::Elevate(_)) {
            return Err("CAD frames have no slab edge or elevation parameters".into());
        }
        if matches!(
            change,
            SlabChange::AddPolygon(_) | SlabChange::SubtractPolygon(_)
        ) && self.arcs.iter().any(Option::is_some)
        {
            return Err("Polygon boolean editing of curved CAD frames is not supported".into());
        }
        let origin = self.points[0];
        let minimum = self
            .points
            .windows(2)
            .map(|p| p[0].distance(p[1]))
            .fold(f64::INFINITY, f64::min);
        let scale = (1. / minimum).max(1.);
        let local = |p: Point| Point::new((p.x - origin.x) * scale, (p.y - origin.y) * scale);
        let mut points: Vec<_> = self.points[..self.points.len() - 1]
            .iter()
            .copied()
            .map(local)
            .collect();
        let arcs = self
            .arcs
            .iter()
            .map(|a| {
                a.map(|mut a| {
                    a.radius *= scale;
                    a
                })
            })
            .collect();
        let contour = SlabContour {
            points: std::mem::take(&mut points),
            arcs,
            ..Default::default()
        };
        let e = Element {
            worksheet: None,
            id: 1,
            name: String::new(),
            story: 0,
            material: Material::Concrete,
            layer: Default::default(),
            renovation: Default::default(),
            design_option: None,
            wall_settings: None,
            wall_contour: None,
            slab_contour: Some(contour),
            opening_joinery: None,
            semantic_key: None,
            manual_lock: false,
            scope: None,
            compiled_from: None,
            manual_override: false,
            shape: Shape::Slab {
                min: Point::default(),
                max: Point::new(1., 1.),
                thickness: 0.1,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        };
        let transformed = match change {
            SlabChange::AddPolygon(p) => {
                SlabChange::AddPolygon(p.iter().copied().map(local).collect())
            }
            SlabChange::SubtractPolygon(p) => {
                SlabChange::SubtractPolygon(p.iter().copied().map(local).collect())
            }
            SlabChange::Fillet(r) => SlabChange::Fillet(r * scale),
            SlabChange::Chamfer(r) => SlabChange::Chamfer(r * scale),
            other => other.clone(),
        };
        let mut output =
            slab_geometry::changed(&e, index, &transformed, local(anchor), local(current))?;
        if output.len() != 1 || !output[0].holes.is_empty() {
            return Err("CAD frame editing currently requires one contour without holes".into());
        }
        let c = output.remove(0);
        let mut points: Vec<_> = c
            .points
            .iter()
            .map(|p| Point::new(origin.x + p.x / scale, origin.y + p.y / scale))
            .collect();
        points.push(points[0]);
        let result = Self {
            points,
            arcs: c
                .arcs
                .iter()
                .map(|a| {
                    a.map(|mut a| {
                        a.radius /= scale;
                        a
                    })
                })
                .collect(),
        };
        result.validate()?;
        Ok(result)
    }
}
fn coincident_overlap(a: &CurveSegment, b: &CurveSegment, tol: f64) -> bool {
    match (a, b) {
        (CurveSegment::Line { .. }, CurveSegment::Line { .. }) => {
            let p = intersections(a, b, tol);
            p.len() > 1 && p[0].distance(*p.last().unwrap()) > tol
        }
        (
            CurveSegment::Arc {
                center: c,
                parameters: pa,
                ..
            },
            CurveSegment::Arc {
                center: d,
                parameters: pb,
                ..
            },
        ) if c.distance(*d) <= tol && (pa.radius - pb.radius).abs() <= tol => {
            [at(a, 0.5), at(b, 0.5)]
                .into_iter()
                .enumerate()
                .any(|(i, p)| {
                    let other = if i == 0 { b } else { a };
                    parameter(other, p, tol).is_some_and(|t| {
                        t > tol / other.length_m() && t < 1. - tol / other.length_m()
                    })
                })
        }
        _ => false,
    }
}
fn segment_extrema(s: &CurveSegment, angle: f64) -> Vec<Point> {
    let mut p = s.endpoints().to_vec();
    if let CurveSegment::Arc {
        center, parameters, ..
    } = s
    {
        for i in 0..4 {
            let a = i as f64 * PI / 2. - angle;
            let q = Point::new(
                center.x + parameters.radius * a.cos(),
                center.y + parameters.radius * a.sin(),
            );
            let tolerance = (center.x.abs().max(center.y.abs()) * f64::EPSILON * 8.)
                .max(parameters.radius * 1e-12)
                .max(1e-14);
            if parameter(s, q, tolerance).is_some() {
                p.push(q);
            }
        }
    }
    p
}
fn segment_bounds(s: &CurveSegment) -> [f64; 4] {
    let p = segment_extrema(s, 0.);
    p.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
    )
}
impl CadFrameGeometry {
    /// The shared contour editor uses the left normal for a line and the
    /// corresponding radial normal for an arc at its touched point.
    pub fn edge_normal(&self, index: usize, anchor: Point) -> Option<Point> {
        let edge = self.segments.get(index)?;
        let direction = match edge {
            CurveSegment::Line { start, end, .. } => Point::new(start.y - end.y, end.x - start.x),
            CurveSegment::Arc {
                center, parameters, ..
            } => {
                let sign = if parameters.clockwise { 1. } else { -1. };
                Point::new(sign * (anchor.x - center.x), sign * (anchor.y - center.y))
            }
        };
        let length = direction.x.hypot(direction.y);
        (length > 0. && length.is_finite())
            .then_some(Point::new(direction.x / length, direction.y / length))
    }
    /// Exact closest point for frame editing hit tests, in source units.
    pub fn closest_boundary(&self, point: Point) -> Option<(usize, Point, f64)> {
        self.segments
            .iter()
            .enumerate()
            .map(|(index, segment)| {
                let [a, b] = segment.endpoints();
                let candidate = match segment {
                    CurveSegment::Line { .. } => {
                        let d = sub(b, a);
                        lerp(a, b, (dot(sub(point, a), d) / dot(d, d)).clamp(0., 1.))
                    }
                    CurveSegment::Arc {
                        center, parameters, ..
                    } => {
                        let d = sub(point, *center);
                        let length = dot(d, d).sqrt();
                        let q = if length > 0. {
                            Point::new(
                                center.x + d.x * parameters.radius / length,
                                center.y + d.y * parameters.radius / length,
                            )
                        } else {
                            a
                        };
                        if parameter(segment, q, self.tolerance).is_some() {
                            q
                        } else if a.distance(point) <= b.distance(point) {
                            a
                        } else {
                            b
                        }
                    }
                };
                (index, candidate, candidate.distance(point))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
    }
    pub fn world_extrema(&self, transform: &Transform) -> Vec<Point> {
        self.segments
            .iter()
            .flat_map(|s| segment_extrema(s, transform.angle.to_radians()))
            .map(|p| transform.world([p.x, p.y]))
            .collect()
    }
    pub fn display_path_with_error(&self, max_error: f64) -> Vec<Point> {
        let error = if max_error.is_finite() && max_error > 0. {
            max_error
        } else {
            1e-6
        };
        let mut p = vec![];
        for s in &self.segments {
            let count = match s {
                CurveSegment::Line { .. } => 1,
                CurveSegment::Arc {
                    parameters,
                    sweep_rad,
                    ..
                } => {
                    let step = (2. * (1. - (error / parameters.radius).min(1.)).acos()).max(1e-6);
                    (sweep_rad.abs() / step).ceil().clamp(1., 65536.) as usize
                }
            };
            for i in 0..count {
                p.push(at(s, i as f64 / count as f64));
            }
        }
        p
    }
    pub fn contains(&self, p: Point, tolerance: f64) -> bool {
        let tol = self.tolerance.max(tolerance.max(0.));
        if !p.finite()
            || p.x < self.bounds[0] - tol
            || p.y < self.bounds[1] - tol
            || p.x > self.bounds[2] + tol
            || p.y > self.bounds[3] + tol
        {
            return false;
        }
        let mut inside = false;
        for s in &self.segments {
            if parameter(s, p, tol).is_some() {
                return true;
            }
            let [a, b] = s.endpoints();
            match s {
                CurveSegment::Line { .. } => {
                    if (a.y > p.y) != (b.y > p.y)
                        && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x
                    {
                        inside = !inside;
                    }
                }
                CurveSegment::Arc {
                    center,
                    parameters,
                    sweep_rad,
                    ..
                } => {
                    let y = (p.y - center.y) / parameters.radius;
                    if y.abs() > 1. {
                        continue;
                    }
                    let x = (1. - y * y).max(0.).sqrt();
                    if x <= f64::EPSILON * 32. {
                        continue;
                    }
                    for cos in [-x, x] {
                        let q = Point::new(center.x + parameters.radius * cos, p.y);
                        if q.x <= p.x {
                            continue;
                        }
                        if let Some(t) = parameter(s, q, tol) {
                            let dy = cos * sweep_rad;
                            let endtol = tol / s.length_m();
                            if (t > endtol && t < 1. - endtol)
                                || (t <= endtol && dy > 0.)
                                || (t >= 1. - endtol && dy < 0.)
                            {
                                inside = !inside;
                            }
                        }
                    }
                }
            }
        }
        inside
    }
    pub fn clip_segment(&self, a: Point, b: Point) -> Vec<[Point; 2]> {
        if a == b {
            return if self.contains(a, 0.) {
                vec![[a, b]]
            } else {
                vec![]
            };
        }
        self.clip_edge(a, b, None)
            .unwrap_or_default()
            .into_iter()
            .map(|e| [e.start, e.end])
            .collect()
    }
    pub fn clip_edge(
        &self,
        start: Point,
        end: Point,
        arc: Option<ArcSegment>,
    ) -> Result<Vec<ClippedEdge>, String> {
        let edge = curve(start, end, arc)?;
        let mut split = vec![0., 1.];
        for boundary in &self.segments {
            for p in intersections(&edge, boundary, self.tolerance) {
                if let Some(t) = parameter(&edge, p, self.tolerance) {
                    split.push(t);
                }
            }
        }
        split.sort_by(f64::total_cmp);
        let t_tol = (self.tolerance / edge.length_m()).min(1e-7);
        split.dedup_by(|a, b| (*a - *b).abs() <= t_tol);
        let mut result = vec![];
        for pair in split.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            if b - a <= t_tol || !self.contains(at(&edge, (a + b) / 2.), 0.) {
                continue;
            }
            let arc = match &edge {
                CurveSegment::Line { .. } => None,
                CurveSegment::Arc {
                    parameters,
                    sweep_rad,
                    ..
                } => Some(ArcSegment {
                    large_arc: sweep_rad.abs() * (b - a) > PI,
                    ..*parameters
                }),
            };
            result.push(ClippedEdge {
                start: at(&edge, a),
                end: at(&edge, b),
                arc,
            });
        }
        Ok(result)
    }
}

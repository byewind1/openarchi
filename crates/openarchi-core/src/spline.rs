//! Original planar cubic Bezier chains. Authored controls are authoritative;
//! bounded polylines and length estimates are derived, never saved as controls.
use crate::model::Point;
use serde::{Deserialize, Serialize};

pub const SPLINE_DERIVATION_VERSION: u32 = 1;
pub const MAX_SEGMENTS: usize = 128;
pub const MAX_DERIVED_POINTS: usize = 8192;
pub const PLAN_TOLERANCE_M: f64 = 0.001;
const LENGTH_GAP_TOLERANCE_M: f64 = 0.001;
// A nonzero cubic can revisit its start at t=1/2. Four initial intervals keep
// small loops/reversals visible even when the whole curve fits the tolerance.
const MIN_DEPTH: u32 = 2;
const MAX_DEPTH: u32 = 32;
const WORLD_LIMIT_M: f64 = 100_000.;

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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplineBasis {
    CubicBezier,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CubicSegment {
    #[serde(deserialize_with = "point")]
    #[schemars(with = "XY")]
    pub start: Point,
    #[serde(deserialize_with = "point")]
    #[schemars(with = "XY")]
    pub control1: Point,
    #[serde(deserialize_with = "point")]
    #[schemars(with = "XY")]
    pub control2: Point,
    #[serde(deserialize_with = "point")]
    #[schemars(with = "XY")]
    pub end: Point,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SplineSpec {
    pub basis: SplineBasis,
    #[schemars(length(min = 1, max = 128))]
    pub segments: Vec<CubicSegment>,
    pub closed: bool,
}
impl Default for SplineSpec {
    fn default() -> Self {
        Self {
            basis: SplineBasis::CubicBezier,
            closed: false,
            segments: vec![CubicSegment {
                start: Point::new(0., 0.),
                control1: Point::new(1., 2.),
                control2: Point::new(2., 2.),
                end: Point::new(3., 0.),
            }],
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SplineSnapshot {
    pub plan_path: Vec<Point>,
    pub edit_nodes: Vec<Point>,
    /// Analytic extrema with a scale-aware f64 safety expansion, not samples.
    /// This is a numerical envelope, not an infinite-precision interval proof.
    pub bounds: [Point; 2],
    /// Midpoint of the numerical length interval, not exact arc length. Chord/
    /// polygon bounds hold in real arithmetic; the added f64 allowance is an
    /// engineering safety margin, not a formally certified interval enclosure.
    pub length_m: f64,
    pub length_error_bound_m: f64,
    pub length_lower_bound_m: f64,
    pub length_upper_bound_m: f64,
}
fn valid_point(p: Point) -> bool {
    p.finite() && p.x.abs() < WORLD_LIMIT_M && p.y.abs() < WORLD_LIMIT_M
}
fn lerp(a: Point, b: Point, t: f64) -> Point {
    // Avoid cancellation at the authoritative endpoints, including derivatives.
    if t == 0. {
        return a;
    }
    if t == 1. {
        return b;
    }
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}
fn subtract(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}

impl CubicSegment {
    pub fn validate(&self) -> Result<(), String> {
        let p = self.controls();
        if p.iter().any(|p| !valid_point(*p)) {
            return Err("Spline controls must be finite with |x|,|y| < 100000 m".into());
        }
        if p.iter().all(|p| *p == self.start) {
            return Err("Spline segment cannot have four identical controls".into());
        }
        Ok(())
    }
    pub fn controls(&self) -> [Point; 4] {
        [self.start, self.control1, self.control2, self.end]
    }
    fn at(&self, t: f64) -> Point {
        if t == 0. {
            return self.start;
        }
        if t == 1. {
            return self.end;
        }
        let a = lerp(self.start, self.control1, t);
        let b = lerp(self.control1, self.control2, t);
        let c = lerp(self.control2, self.end, t);
        lerp(lerp(a, b, t), lerp(b, c, t), t)
    }
    pub fn evaluate(&self, t: f64) -> Result<Point, String> {
        self.validate()?;
        if !t.is_finite() || !(0. ..=1.).contains(&t) {
            return Err("Bezier parameter t must be in [0,1]".into());
        }
        Ok(self.at(t))
    }
    pub fn derivative(&self, t: f64) -> Result<Point, String> {
        self.validate()?;
        if !t.is_finite() || !(0. ..=1.).contains(&t) {
            return Err("Bezier parameter t must be in [0,1]".into());
        }
        let a = subtract(self.control1, self.start);
        let b = subtract(self.control2, self.control1);
        let c = subtract(self.end, self.control2);
        let d = lerp(lerp(a, b, t), lerp(b, c, t), t);
        Ok(Point::new(3. * d.x, 3. * d.y))
    }
    pub fn bounds(&self) -> Result<[Point; 2], String> {
        self.validate()?;
        let mut lo = Point::new(self.start.x.min(self.end.x), self.start.y.min(self.end.y));
        let mut hi = Point::new(self.start.x.max(self.end.x), self.start.y.max(self.end.y));
        for coordinates in [
            [self.start.x, self.control1.x, self.control2.x, self.end.x],
            [self.start.y, self.control1.y, self.control2.y, self.end.y],
        ] {
            for t in extrema_roots(coordinates) {
                let p = self.at(t);
                lo.x = lo.x.min(p.x);
                lo.y = lo.y.min(p.y);
                hi.x = hi.x.max(p.x);
                hi.y = hi.y.max(p.y);
            }
        }
        // Derivative roots and de Casteljau evaluations use f64 arithmetic.
        // Expand by 64 eps times the authored coordinate scale per axis and
        // one outward ULP. The allowance covers ordinary operation roundoff,
        // especially a millimetre curve translated tens of kilometres; it is
        // an explicit numerical safety policy, not exact interval arithmetic.
        let controls = self.controls();
        let x_scale = controls.iter().fold(1_f64, |s, p| s.max(p.x.abs()));
        let y_scale = controls.iter().fold(1_f64, |s, p| s.max(p.y.abs()));
        let dx = 64. * f64::EPSILON * x_scale;
        let dy = 64. * f64::EPSILON * y_scale;
        lo = Point::new((lo.x - dx).next_down(), (lo.y - dy).next_down());
        hi = Point::new((hi.x + dx).next_up(), (hi.y + dy).next_up());
        Ok([lo, hi])
    }
    pub fn split(&self) -> [Self; 2] {
        let a = lerp(self.start, self.control1, 0.5);
        let b = lerp(self.control1, self.control2, 0.5);
        let c = lerp(self.control2, self.end, 0.5);
        let d = lerp(a, b, 0.5);
        let e = lerp(b, c, 0.5);
        let middle = lerp(d, e, 0.5);
        [
            Self {
                start: self.start,
                control1: a,
                control2: d,
                end: middle,
            },
            Self {
                start: middle,
                control1: e,
                control2: c,
                end: self.end,
            },
        ]
    }
    fn chord_and_polygon(&self) -> (f64, f64) {
        (
            self.start.distance(self.end),
            self.start.distance(self.control1)
                + self.control1.distance(self.control2)
                + self.control2.distance(self.end),
        )
    }
}

/// Solve derivative/3 = a*t²+b*t+c using local differences and stable q roots.
/// Normalization avoids classifying a small curve on a large translation as flat.
fn extrema_roots(p: [f64; 4]) -> Vec<f64> {
    let d0 = p[1] - p[0];
    let d1 = p[2] - p[1];
    let d2 = p[3] - p[2];
    let (a, b, c) = (d0 - 2. * d1 + d2, 2. * (d1 - d0), d0);
    let scale = a.abs().max(b.abs()).max(c.abs());
    if scale == 0. {
        return vec![];
    }
    let (a, b, c) = (a / scale, b / scale, c / scale);
    let epsilon = 32. * f64::EPSILON;
    let mut roots = Vec::with_capacity(2);
    if a.abs() <= epsilon {
        if b.abs() > epsilon {
            roots.push(-c / b);
        }
    } else {
        let discriminant = b.mul_add(b, -4. * a * c);
        let tolerance = epsilon * (b * b + (4. * a * c).abs());
        if discriminant >= -tolerance {
            let sqrt = discriminant.max(0.).sqrt();
            let q = -0.5 * (b + sqrt.copysign(b));
            if q == 0. {
                roots.push(-b / (2. * a));
            } else {
                roots.push(q / a);
                roots.push(c / q);
            }
        }
    }
    roots.retain(|t| t.is_finite() && *t > 0. && *t < 1.);
    roots
}
fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let d = subtract(b, a);
    let length2 = d.x * d.x + d.y * d.y;
    if length2 == 0. {
        return p.distance(a);
    }
    let v = subtract(p, a);
    let t = ((v.x * d.x + v.y * d.y) / length2).clamp(0., 1.);
    p.distance(lerp(a, b, t))
}

impl SplineSpec {
    /// Structural validation only. Snapshot additionally enforces the shared
    /// tessellation budget; application preparation must validate that snapshot.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_SEGMENTS).contains(&self.segments.len()) {
            return Err("Spline requires 1..128 cubic segments".into());
        }
        for segment in &self.segments {
            segment.validate()?;
        }
        if self.segments.windows(2).any(|p| p[0].end != p[1].start) {
            return Err("Adjacent spline endpoints must be exactly equal".into());
        }
        if self.closed && self.segments.last().unwrap().end != self.segments[0].start {
            return Err("Closed spline endpoints must be exactly equal".into());
        }
        Ok(())
    }
    pub fn snapshot(&self) -> Result<SplineSnapshot, String> {
        snapshot(self)
    }
    pub fn translate_unchecked(&mut self, offset: Point) {
        for segment in &mut self.segments {
            for p in [
                &mut segment.start,
                &mut segment.control1,
                &mut segment.control2,
                &mut segment.end,
            ] {
                p.x += offset.x;
                p.y += offset.y;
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
        if !valid_point(origin)
            || !valid_point(offset)
            || !angle_degrees.is_finite()
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("Invalid spline similarity transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let f = |p: Point| {
            let x = (p.x - origin.x) * scale * if mirror { -1. } else { 1. };
            let y = (p.y - origin.y) * scale;
            Point::new(
                origin.x + x * cos - y * sin + offset.x,
                origin.y + x * sin + y * cos + offset.y,
            )
        };
        let mut next = self.clone();
        for segment in &mut next.segments {
            segment.start = f(segment.start);
            segment.control1 = f(segment.control1);
            segment.control2 = f(segment.control2);
            segment.end = f(segment.end);
        }
        next.snapshot()?;
        *self = next;
        Ok(())
    }
}

pub fn snapshot(spec: &SplineSpec) -> Result<SplineSnapshot, String> {
    spec.validate()?;
    let mut bounds = spec.segments[0].bounds()?;
    let mut plan_path = vec![spec.segments[0].start];
    let mut edit_nodes = Vec::with_capacity(spec.segments.len() * 4);
    let mut lower = 0.;
    let mut upper = 0.;
    let mut visited = 0usize;
    let budget = LENGTH_GAP_TOLERANCE_M / spec.segments.len() as f64;
    let mut coordinate_scale = 1_f64;
    for segment in &spec.segments {
        let segment_path_start = plan_path.len() - 1;
        let b = segment.bounds()?;
        bounds[0].x = bounds[0].x.min(b[0].x);
        bounds[0].y = bounds[0].y.min(b[0].y);
        bounds[1].x = bounds[1].x.max(b[1].x);
        bounds[1].y = bounds[1].y.max(b[1].y);
        for p in segment.controls() {
            coordinate_scale = coordinate_scale.max(p.x.abs()).max(p.y.abs());
            edit_nodes.push(p);
        }
        let mut pending = vec![(*segment, 0u32, 1_f64)];
        while let Some((part, depth, weight)) = pending.pop() {
            visited += 1;
            if visited > 2 * MAX_DERIVED_POINTS {
                return Err("Spline tessellation work budget exceeded".into());
            }
            let (chord, polygon) = part.chord_and_polygon();
            let flat = distance_to_segment(part.control1, part.start, part.end)
                .max(distance_to_segment(part.control2, part.start, part.end));
            // Finite-segment distance catches endpoint-coincident loops; the
            // polygon/chord gap also catches collinear reversals and cusps.
            if depth >= MIN_DEPTH
                && flat <= PLAN_TOLERANCE_M
                && (polygon - chord).max(0.) <= budget * weight
            {
                if plan_path.len() >= MAX_DERIVED_POINTS {
                    return Err("Spline tessellation point budget exceeded".into());
                }
                plan_path.push(part.end);
                lower += chord;
                upper += polygon.max(chord);
            } else {
                if depth >= MAX_DEPTH {
                    return Err("Spline tessellation depth budget exceeded".into());
                }
                let [left, right] = part.split();
                pending.push((right, depth + 1, weight * 0.5));
                pending.push((left, depth + 1, weight * 0.5));
            }
        }
        // Every subdivision already preserves the right endpoint verbatim.
        // Keep the public polyline contract explicit, including tiny terminal
        // coordinates that would disappear in an evaluated lerp at t=1.
        *plan_path.last_mut().expect("nonempty spline path") = segment.end;
        if plan_path[segment_path_start..]
            .iter()
            .all(|p| *p == segment.start)
        {
            return Err("Spline segment display collapsed below floating-point resolution".into());
        }
    }
    // In exact arithmetic chord sums bound length below and control polygons
    // above. Include a conservative arithmetic allowance for f64 subdivisions,
    // coordinate translations and summation rather than claim exact intervals.
    let roundoff = 128. * f64::EPSILON * (upper + coordinate_scale * visited as f64 + 1.);
    let lower = (lower - roundoff).max(0.);
    let upper = upper + roundoff;
    if !lower.is_finite() || !upper.is_finite() {
        return Err("Nonfinite spline length bounds".into());
    }
    Ok(SplineSnapshot {
        plan_path,
        edit_nodes,
        bounds,
        length_m: lower + (upper - lower) * 0.5,
        length_error_bound_m: (upper - lower) * 0.5,
        length_lower_bound_m: lower,
        length_upper_bound_m: upper,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: f64, b: f64, epsilon: f64) {
        assert!((a - b).abs() <= epsilon, "{a} != {b}");
    }
    fn one(segment: CubicSegment, closed: bool) -> SplineSpec {
        SplineSpec {
            basis: SplineBasis::CubicBezier,
            segments: vec![segment],
            closed,
        }
    }
    #[test]
    fn cubic_evaluation_derivative_and_analytic_extrema_have_independent_answers() {
        let segment = SplineSpec::default().segments[0];
        assert_eq!(segment.evaluate(0.).unwrap(), Point::new(0., 0.));
        assert_eq!(segment.evaluate(0.5).unwrap(), Point::new(1.5, 1.5));
        assert_eq!(segment.derivative(0.).unwrap(), Point::new(3., 6.));
        assert_eq!(segment.derivative(1.).unwrap(), Point::new(3., -6.));
        let bounds = segment.bounds().unwrap();
        assert!(bounds[0].x <= 0. && bounds[0].y <= 0. && bounds[1].x >= 3. && bounds[1].y >= 1.5);
        close(bounds[0].x, 0., 1e-12);
        close(bounds[1].y, 1.5, 1e-12);
        // B(t)=(3t,6t(1-t)); integrate sqrt(9+36(1-2t)^2) analytically.
        let exact = 1.5 * 5_f64.sqrt() + 0.75 * 2_f64.asinh();
        let s = one(segment, false).snapshot().unwrap();
        assert!(s.length_lower_bound_m <= exact && exact <= s.length_upper_bound_m);
        assert!((s.length_m - exact).abs() <= s.length_error_bound_m);
        assert!(s.length_error_bound_m < 0.001);
    }
    #[test]
    fn straight_curve_and_collinear_reversal_do_not_share_a_flatness_shortcut() {
        let line = CubicSegment {
            start: Point::new(0., 0.),
            control1: Point::new(1., 0.),
            control2: Point::new(2., 0.),
            end: Point::new(3., 0.),
        };
        let straight = one(line, false).snapshot().unwrap();
        assert_eq!(straight.plan_path.len(), 5);
        close(straight.length_m, 3., 1e-10);
        let reversal = CubicSegment {
            start: Point::default(),
            control1: Point::new(3., 0.),
            control2: Point::new(-3., 0.),
            end: Point::default(),
        };
        let s = one(reversal, true).snapshot().unwrap();
        close(s.bounds[0].x, -3_f64.sqrt() / 2., 1e-12);
        close(s.bounds[1].x, 3_f64.sqrt() / 2., 1e-12);
        let exact = 2. * 3_f64.sqrt();
        assert!(s.length_lower_bound_m <= exact && exact <= s.length_upper_bound_m);
        assert!(s.plan_path.len() > 4);
        assert_eq!(s.plan_path.first(), s.plan_path.last());
    }
    #[test]
    fn endpoint_loop_and_coincident_handles_remain_valid_curves() {
        let looped = CubicSegment {
            start: Point::default(),
            control1: Point::new(3., 3.),
            control2: Point::new(-3., 3.),
            end: Point::default(),
        };
        let b = looped.bounds().unwrap();
        close(b[1].y, 2.25, 1e-12);
        assert!(b[0].x < 0. && b[1].x > 0.);
        assert!(one(looped, true).snapshot().unwrap().plan_path.len() > 4);
        let repeated = CubicSegment {
            start: Point::default(),
            control1: Point::default(),
            control2: Point::new(2., 0.),
            end: Point::new(2., 0.),
        };
        assert_eq!(repeated.derivative(0.).unwrap(), Point::default());
        close(one(repeated, false).snapshot().unwrap().length_m, 2., 1e-10);
    }
    #[test]
    fn root_solver_handles_nearly_linear_derivatives_and_large_translations() {
        let near = CubicSegment {
            start: Point::default(),
            control1: Point::new(1., 0.),
            control2: Point::new(1., 0.),
            end: Point::new(1e-14, 0.),
        };
        close(near.bounds().unwrap()[1].x, 0.75, 1e-13);
        let tiny = CubicSegment {
            start: Point::new(90000., 90000.),
            control1: Point::new(90000.01, 90000.02),
            control2: Point::new(90000.02, 90000.02),
            end: Point::new(90000.03, 90000.),
        };
        let bounds = tiny.bounds().unwrap();
        close(bounds[1].y, 90000.015, 2e-9);
        close(bounds[1].x, 90000.03, 2e-9);
        let translated = one(tiny, false).snapshot().unwrap();
        assert!(translated.length_m > 0.03 && translated.length_m < 0.06);
    }
    #[test]
    fn chain_validation_transform_and_resource_limits_are_explicit() {
        let mut spec = SplineSpec::default();
        let old = spec.clone();
        spec.transform(Point::default(), 90., 2., true, Point::new(1., 2.))
            .unwrap();
        close(spec.segments[0].end.x, 1., 1e-12);
        close(spec.segments[0].end.y, -4., 1e-12);
        let current = spec.clone();
        assert!(
            spec.transform(Point::default(), 0., 0., false, Point::default())
                .is_err()
        );
        assert_eq!(spec, current);
        let mut invalid = old.clone();
        invalid.closed = true;
        assert!(invalid.validate().is_err());
        invalid = old.clone();
        invalid.segments.push(old.segments[0]);
        assert!(invalid.validate().is_err());
        let point = CubicSegment {
            start: Point::default(),
            control1: Point::default(),
            control2: Point::default(),
            end: Point::default(),
        };
        assert!(one(point, false).validate().is_err());
        let huge = CubicSegment {
            start: Point::default(),
            control1: Point::new(90000., 90000.),
            control2: Point::new(-90000., 90000.),
            end: Point::default(),
        };
        let costly = SplineSpec {
            basis: SplineBasis::CubicBezier,
            closed: true,
            segments: vec![huge; 128],
        };
        assert!(costly.validate().is_ok());
        assert!(costly.snapshot().unwrap_err().contains("budget"));
        let mut wire = serde_json::to_value(&old).unwrap();
        wire["segments"][0]["start"]["z"] = serde_json::json!(1.);
        assert!(serde_json::from_value::<SplineSpec>(wire).is_err());
    }

    #[test]
    fn endpoint_cancellation_and_translated_submillimetre_extrema_stay_enclosed() {
        let terminal = CubicSegment {
            start: Point::default(),
            control1: Point::new(99999., 0.),
            control2: Point::new(99999., 0.),
            end: Point::new(-1e-12, 0.),
        };
        assert_eq!(terminal.evaluate(0.).unwrap(), terminal.start);
        assert_eq!(terminal.evaluate(1.).unwrap(), terminal.end);
        let path = one(terminal, false).snapshot().unwrap().plan_path;
        assert_eq!(path.first(), Some(&terminal.start));
        assert_eq!(path.last(), Some(&terminal.end));

        let translated = CubicSegment {
            start: Point::new(0., 90000.),
            control1: Point::new(1., 90000.002),
            control2: Point::new(2., 90000.002),
            end: Point::new(3., 90000.),
        };
        // At t=1/2 the exact Bernstein weights are [1,3,3,1]/8.
        // For these represented f64 controls the mathematical maximum is
        // about 90000.0014999999948486; plain de Casteljau rounds below it.
        let mathematical_max = 90000.0014999999948486_f64;
        let bounds = translated.bounds().unwrap();
        assert!(bounds[0].y <= 90000.);
        assert!(bounds[1].y >= mathematical_max);
        assert!(bounds[1].y - mathematical_max < 2e-9);
    }

    #[test]
    fn sub_tolerance_closed_loops_and_midpoint_reversals_keep_visible_samples() {
        for control2 in [Point::new(-0.0001, 0.0001), Point::new(-0.0001, -0.0001)] {
            let segment = CubicSegment {
                start: Point::default(),
                control1: Point::new(0.0001, 0.0001),
                control2,
                end: Point::default(),
            };
            let result = one(segment, true).snapshot().unwrap();
            assert!(result.plan_path.len() >= 5);
            assert!(result.plan_path.iter().any(|p| *p != segment.start));
            assert!(
                result
                    .plan_path
                    .windows(2)
                    .map(|p| p[0].distance(p[1]))
                    .sum::<f64>()
                    > 0.
            );
            assert_eq!(result.plan_path.first(), result.plan_path.last());
        }
    }
}

//! Original single-storey planar grid axis. Endpoints are marker centres.
//! Paths and centred horizontal labels are derived, never separate elements.
use crate::model::Point;
use serde::{Deserialize, Serialize};

pub const GRID_ELEMENT_DERIVATION_VERSION: u32 = 1;
pub const PLAN_TOLERANCE_M: f64 = 0.001;
pub const MAX_CIRCLE_SEGMENTS: usize = 1024;
pub const MAX_DERIVED_POINTS: usize = 4096;
pub const MAX_LABEL_CHARS: usize = 32;
pub const MAX_LABEL_BYTES: usize = 128;
const WORLD_LIMIT_M: f64 = 100_000.;
const MIN_AXIS_LENGTH_M: f64 = 0.000001;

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
pub enum GridLinePattern {
    Solid,
    DashDot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GridElementSpec {
    #[serde(deserialize_with = "point")]
    #[schemars(with = "XY")]
    pub start: Point,
    #[serde(deserialize_with = "point")]
    #[schemars(with = "XY")]
    pub end: Point,
    #[schemars(length(min = 1, max = 32))]
    pub label: String,
    pub marker_start: bool,
    pub marker_end: bool,
    #[schemars(range(min = 0.0001, max = 100.0))]
    pub radius_m: f64,
    #[schemars(range(min = 0.0001, max = 100.0))]
    pub text_height_m: f64,
    pub line_pattern: GridLinePattern,
}

impl Default for GridElementSpec {
    fn default() -> Self {
        Self {
            start: Point::new(0., 0.),
            end: Point::new(8., 0.),
            label: "A".into(),
            marker_start: true,
            marker_end: true,
            radius_m: 0.3,
            text_height_m: 0.25,
            line_pattern: GridLinePattern::Solid,
        }
    }
}

/// Centre is an anchor, not a guessed glyph origin. The rendering consumer uses
/// actual font metrics to centre the text and supplies approximate text bounds.
/// Text always has angle=0 and width_factor=1 in project XY, including transforms.
#[derive(Clone, Debug, PartialEq)]
pub struct GridText {
    pub center: Point,
    pub text: String,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GridElementSnapshot {
    /// First path is the inset axis; subsequent paths are closed marker circles.
    pub plan_paths: Vec<Vec<Point>>,
    pub text_runs: Vec<GridText>,
    pub edit_nodes: Vec<Point>,
    /// Analytic line/circle bounds with an f64 engineering allowance; does not
    /// include glyph bounds. Drafting must union and validate its text bounds.
    pub bounds: [Point; 2],
    pub baseline_length_m: f64,
    pub visible_axis_length_m: f64,
    pub visible_marker_count: usize,
}

fn valid_point(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.x.abs() < WORLD_LIMIT_M && p.y.abs() < WORLD_LIMIT_M
}
fn valid_size(value: f64) -> bool {
    value.is_finite() && (0.0001..=100.).contains(&value)
}
fn include(bounds: &mut [Point; 2], p: Point) {
    bounds[0].x = bounds[0].x.min(p.x);
    bounds[0].y = bounds[0].y.min(p.y);
    bounds[1].x = bounds[1].x.max(p.x);
    bounds[1].y = bounds[1].y.max(p.y);
}

impl GridElementSpec {
    /// Complete derivation validation, including circle bounds and sample budget.
    pub fn validate(&self) -> Result<(), String> {
        self.snapshot().map(|_| ())
    }

    pub fn snapshot(&self) -> Result<GridElementSnapshot, String> {
        if !valid_point(self.start) || !valid_point(self.end) {
            return Err("Grid axis endpoints must be finite and inside model bounds".into());
        }
        if !valid_size(self.radius_m) || !valid_size(self.text_height_m) {
            return Err("Grid radius and text height must be within 0.0001..100 metres".into());
        }
        if self.label.trim().is_empty()
            || self.label.len() > MAX_LABEL_BYTES
            || self.label.chars().count() > MAX_LABEL_CHARS
            || self
                .label
                .chars()
                .any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}')
        {
            return Err("Grid label must be a visible single line of at most 32 characters and 128 UTF-8 bytes".into());
        }
        let length = self.start.distance(self.end);
        let markers = usize::from(self.marker_start) + usize::from(self.marker_end);
        let trim = markers as f64 * self.radius_m;
        let boundary_allowance = 8. * f64::EPSILON * length.max(trim).max(1.);
        if !length.is_finite() || length <= trim + MIN_AXIS_LENGTH_M + boundary_allowance {
            return Err("Grid axis is too short for its enabled marker radii".into());
        }
        let ux = (self.end.x - self.start.x) / length;
        let uy = (self.end.y - self.start.y) / length;
        let a = if self.marker_start {
            Point::new(
                self.start.x + self.radius_m * ux,
                self.start.y + self.radius_m * uy,
            )
        } else {
            self.start
        };
        let b = if self.marker_end {
            Point::new(
                self.end.x - self.radius_m * ux,
                self.end.y - self.radius_m * uy,
            )
        } else {
            self.end
        };
        let mut result = GridElementSnapshot {
            plan_paths: vec![vec![a, b]],
            text_runs: Vec::with_capacity(markers),
            edit_nodes: vec![self.start, self.end],
            bounds: [
                Point::new(a.x.min(b.x), a.y.min(b.y)),
                Point::new(a.x.max(b.x), a.y.max(b.y)),
            ],
            baseline_length_m: length,
            visible_axis_length_m: length - trim,
            visible_marker_count: markers,
        };
        if markers > 0 {
            // Chord sagitta r*(1-cos(pi/N)) <= 1 mm. The radius bound
            // prevents cancellation in acos from approaching an unbounded N.
            let half_angle = (1. - (PLAN_TOLERANCE_M / self.radius_m).min(1.)).acos();
            let count = (std::f64::consts::PI / half_angle).ceil().max(16.) as usize;
            if !half_angle.is_finite()
                || count > MAX_CIRCLE_SEGMENTS
                || 2 + markers * (count + 1) > MAX_DERIVED_POINTS
            {
                return Err("Grid marker sampling budget exceeded".into());
            }
            for (enabled, center) in [(self.marker_start, self.start), (self.marker_end, self.end)]
            {
                if !enabled {
                    continue;
                }
                let lo = Point::new(center.x - self.radius_m, center.y - self.radius_m);
                let hi = Point::new(center.x + self.radius_m, center.y + self.radius_m);
                if !valid_point(lo) || !valid_point(hi) {
                    return Err("Grid marker extends outside model bounds".into());
                }
                include(&mut result.bounds, lo);
                include(&mut result.bounds, hi);
                let mut circle = Vec::with_capacity(count + 1);
                for index in 0..count {
                    let angle = std::f64::consts::TAU * index as f64 / count as f64;
                    let (sin, cos) = angle.sin_cos();
                    circle.push(Point::new(
                        center.x + self.radius_m * cos,
                        center.y + self.radius_m * sin,
                    ));
                }
                circle.push(circle[0]);
                result.plan_paths.push(circle);
                result.text_runs.push(GridText {
                    center,
                    text: self.label.clone(),
                    height: self.text_height_m,
                });
            }
        }
        for path in &result.plan_paths {
            if path.iter().any(|p| !valid_point(*p)) {
                return Err("Grid derived path exceeds finite model bounds".into());
            }
        }
        // Engineering outward margin for f64 additions; not interval arithmetic.
        let magnitude = result
            .bounds
            .iter()
            .fold(1_f64, |v, p| v.max(p.x.abs()).max(p.y.abs()));
        let allowance = 16. * f64::EPSILON * magnitude;
        result.bounds[0].x = (result.bounds[0].x - allowance).next_down();
        result.bounds[0].y = (result.bounds[0].y - allowance).next_down();
        result.bounds[1].x = (result.bounds[1].x + allowance).next_up();
        result.bounds[1].y = (result.bounds[1].y + allowance).next_up();
        if result.bounds.iter().any(|p| !valid_point(*p)) {
            return Err("Grid conservative bounds exceed model limits".into());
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
            return Err("Invalid grid similarity transform".into());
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
        next.start = f(self.start);
        next.end = f(self.end);
        next.radius_m *= scale;
        next.text_height_m *= scale;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

pub fn snapshot(spec: &GridElementSpec) -> Result<GridElementSnapshot, String> {
    spec.snapshot()
}

/// Deterministic architectural point-dash axis: 2.5 mm dash, 1.2 mm gap,
/// 0.35 mm dot, 1.2 mm gap on paper. `scale` is the drawing denominator.
pub fn dash_dot_segment(a: Point, b: Point, scale: u32) -> Vec<Vec<Point>> {
    let length = a.distance(b);
    if !length.is_finite() || length <= 1e-9 {
        return Vec::new();
    }
    let mm = f64::from(scale.max(1)) / 1000.;
    let pattern = [
        (2.5 * mm, true),
        (1.2 * mm, false),
        (0.35 * mm, true),
        (1.2 * mm, false),
    ];
    let mut out = Vec::new();
    let mut s = 0.;
    let mut index = 0;
    let mut guard = 0usize;
    while s < length && guard < 100_000 {
        guard += 1;
        let (span, visible) = pattern[index % pattern.len()];
        let end = (s + span).min(length);
        if visible && end > s {
            let p0 = Point::new(
                a.x + (b.x - a.x) * s / length,
                a.y + (b.y - a.y) * s / length,
            );
            let p1 = Point::new(
                a.x + (b.x - a.x) * end / length,
                a.y + (b.y - a.y) * end / length,
            );
            out.push(vec![p0, p1]);
        }
        s = end;
        index += 1;
    }
    out
}

/// Convert one GridElement's derived plan paths to printable vector rings.
/// The first derived ring is the inset axis; marker circles follow unchanged.
pub fn printed_paths(
    snapshot: &GridElementSnapshot,
    pattern: GridLinePattern,
    scale: u32,
) -> Vec<Vec<Point>> {
    let Some((axis, markers)) = snapshot.plan_paths.split_first() else {
        return Vec::new();
    };
    let mut out = match pattern {
        GridLinePattern::Solid => vec![axis.clone()],
        GridLinePattern::DashDot if axis.len() == 2 => dash_dot_segment(axis[0], axis[1], scale),
        GridLinePattern::DashDot => Vec::new(),
    };
    out.extend_from_slice(markers);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn diagonal_axis_centres_insets_and_circle_error_are_independent() {
        let spec = GridElementSpec {
            end: Point::new(3., 4.),
            radius_m: 0.5,
            label: "轴1".into(),
            ..Default::default()
        };
        let g = spec.snapshot().unwrap();
        close(g.baseline_length_m, 5.);
        close(g.visible_axis_length_m, 4.);
        assert_eq!(
            g.plan_paths[0],
            vec![Point::new(0.3, 0.4), Point::new(2.7, 3.6)]
        );
        assert_eq!(g.edit_nodes, vec![spec.start, spec.end]);
        assert_eq!(g.visible_marker_count, 2);
        assert_eq!(g.text_runs[0].center, spec.start);
        assert_eq!(g.text_runs[1].center, spec.end);
        assert!(
            g.text_runs
                .iter()
                .all(|t| t.text == "轴1" && t.height == 0.25)
        );
        for (path, center) in g.plan_paths[1..].iter().zip([spec.start, spec.end]) {
            assert_eq!(path.first(), path.last());
            for pair in path.windows(2) {
                close(pair[0].distance(center), 0.5);
                let middle = Point::new((pair[0].x + pair[1].x) / 2., (pair[0].y + pair[1].y) / 2.);
                assert!(0.5 - middle.distance(center) <= PLAN_TOLERANCE_M + 1e-12);
            }
        }
        close(g.bounds[0].x, -0.5);
        close(g.bounds[0].y, -0.5);
        close(g.bounds[1].x, 3.5);
        close(g.bounds[1].y, 4.5);
    }

    #[test]
    fn marker_switches_preserve_centres_and_hidden_label_parameters() {
        for (start, end, count) in [
            (false, false, 0),
            (true, false, 1),
            (false, true, 1),
            (true, true, 2),
        ] {
            let spec = GridElementSpec {
                marker_start: start,
                marker_end: end,
                ..Default::default()
            };
            let g = spec.snapshot().unwrap();
            assert_eq!(g.text_runs.len(), count);
            assert_eq!(g.plan_paths.len(), 1 + count);
            assert_eq!(g.visible_marker_count, count);
            close(g.plan_paths[0][0].x, if start { 0.3 } else { 0. });
            close(g.plan_paths[0][1].x, if end { 7.7 } else { 8. });
            close(g.visible_axis_length_m, 8. - count as f64 * 0.3);
            assert_eq!(spec.label, "A");
        }
        let spec = GridElementSpec {
            radius_m: 100.,
            end: Point::new(300., 0.),
            ..Default::default()
        };
        let g = spec.snapshot().unwrap();
        assert!(g.plan_paths.iter().map(Vec::len).sum::<usize>() <= MAX_DERIVED_POINTS);
        assert!(g.plan_paths[1].len() <= MAX_CIRCLE_SEGMENTS + 1);
    }

    #[test]
    fn invalid_geometry_labels_and_unknown_parameters_refuse() {
        for label in ["", "  ", "a\nb", "a\tb", "a\u{2028}b", "a\u{2029}b"] {
            assert!(
                GridElementSpec {
                    label: label.into(),
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            GridElementSpec {
                label: "轴".repeat(33),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            GridElementSpec {
                label: "🦀".repeat(32),
                ..Default::default()
            }
            .validate()
            .is_ok()
        );
        for value in [0., -1., f64::NAN, f64::INFINITY, 100.1] {
            assert!(
                GridElementSpec {
                    radius_m: value,
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
            assert!(
                GridElementSpec {
                    text_height_m: value,
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
        }
        for (a, b, length) in [
            (true, true, 0.600001),
            (true, false, 0.300001),
            (false, false, 0.000001),
        ] {
            assert!(
                GridElementSpec {
                    marker_start: a,
                    marker_end: b,
                    end: Point::new(length, 0.),
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            GridElementSpec {
                start: Point::new(99999.9, 0.),
                end: Point::new(99990., 0.),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        let mut wire = serde_json::to_value(GridElementSpec::default()).unwrap();
        wire["start"]["z"] = serde_json::json!(1.);
        assert!(serde_json::from_value::<GridElementSpec>(wire).is_err());
        let mut wire = serde_json::to_value(GridElementSpec::default()).unwrap();
        wire["line_pattern"] = serde_json::json!("dash_dot");
        let parsed: GridElementSpec = serde_json::from_value(wire).unwrap();
        assert_eq!(parsed.line_pattern, GridLinePattern::DashDot);
        let mut wire = serde_json::to_value(GridElementSpec::default()).unwrap();
        wire["line_pattern"] = serde_json::json!("dotted");
        assert!(serde_json::from_value::<GridElementSpec>(wire).is_err());
    }

    #[test]
    fn transforms_scale_geometry_and_keep_centred_text_horizontal_atomically() {
        let mut spec = GridElementSpec::default();
        spec.transform(Point::default(), 90., 2., true, Point::new(1., 2.))
            .unwrap();
        close(spec.start.x, 1.);
        close(spec.start.y, 2.);
        close(spec.end.x, 1.);
        close(spec.end.y, -14.);
        close(spec.radius_m, 0.6);
        close(spec.text_height_m, 0.5);
        let g = spec.snapshot().unwrap();
        assert_eq!(g.text_runs[1].center, spec.end);
        assert_eq!(g.text_runs[1].text, "A");
        let before = spec.clone();
        assert!(
            spec.transform(Point::default(), 0., 0., false, Point::default())
                .is_err()
        );
        assert_eq!(spec, before);
        assert!(
            spec.transform(Point::default(), 0., 1000., false, Point::default())
                .is_err()
        );
        assert_eq!(spec, before);
        spec.translate_unchecked(Point::new(2., 3.));
        close(spec.start.x, 3.);
        close(spec.start.y, 5.);
        close(spec.radius_m, 0.6);
    }
}

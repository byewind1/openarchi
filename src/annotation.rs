//! Authored annotation parameters. Static geometry is explicit; associative
//! linear dimensions resolve two wall-endpoint anchors live at derivation and
//! never guess hosts, rebind topology or persist generated text/line elements.
use crate::model::{Point, Project};
use serde::{Deserialize, Serialize};

pub const ANNOTATION_DERIVATION_VERSION: u32 = 1;
pub const MIN_LENGTH_M: f64 = 1e-6;
pub const MAX_TEXT_BYTES: usize = 4096;
pub const MAX_DERIVED_POINTS: usize = 256;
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
pub enum AnnotationMode {
    Static,
    /// Linear dimensions with two wall-endpoint anchors: values and witness
    /// geometry are resolved live from the host wall each derivation, so
    /// moving or stretching the wall updates the dimension without touching
    /// the annotation element itself.
    Associative,
}

/// One associative anchor: a wall reference-line endpoint. Node anchors on
/// polygonal elements stay explicitly deferred because outline indices are
/// not stable under insert/split (see
/// docs/features/autonomous-dimensions/contract.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DimensionAnchor {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionSource {
    pub element: u64,
    pub anchor: DimensionAnchor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AnnotationGeometry {
    Linear {
        #[serde(deserialize_with = "point")]
        #[schemars(with = "XY")]
        start: Point,
        #[serde(deserialize_with = "point")]
        #[schemars(with = "XY")]
        end: Point,
        axis_degrees: f64,
        offset_m: f64,
        /// Associative endpoints resolved live from host walls. Present only
        /// with `AnnotationMode::Associative`; `start`/`end` then mirror the
        /// last resolution and matter only as the static fallback after an
        /// explicit detach.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<[DimensionSource; 2]>,
    },
    Level {
        #[serde(deserialize_with = "point")]
        #[schemars(with = "XY")]
        position: Point,
        elevation_m: f64,
        datum_m: f64,
    },
    Radial {
        #[serde(deserialize_with = "point")]
        #[schemars(with = "XY")]
        center: Point,
        radius_m: f64,
        angle_degrees: f64,
    },
    Angular {
        #[serde(deserialize_with = "point")]
        #[schemars(with = "XY")]
        center: Point,
        start_angle_degrees: f64,
        end_angle_degrees: f64,
        clockwise: bool,
        arc_radius_m: f64,
    },
    Label {
        #[serde(deserialize_with = "point")]
        #[schemars(with = "XY")]
        position: Point,
        /// Coincident anchor and position explicitly mean no leader.
        #[serde(deserialize_with = "point")]
        #[schemars(with = "XY")]
        anchor: Point,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnnotationSpec {
    pub mode: AnnotationMode,
    pub geometry: AnnotationGeometry,
    pub text_height_m: f64,
    pub marker_size_m: f64,
    #[schemars(range(min = 0, max = 6))]
    pub length_decimals: u8,
    #[schemars(range(min = 0, max = 6))]
    pub angle_decimals: u8,
}
impl Default for AnnotationSpec {
    fn default() -> Self {
        Self {
            mode: AnnotationMode::Static,
            geometry: AnnotationGeometry::Linear {
                start: Point::new(0., 0.),
                end: Point::new(3., 0.),
                axis_degrees: 0.,
                offset_m: 0.5,
                source: None,
            },
            text_height_m: 0.25,
            marker_size_m: 0.08,
            length_decimals: 3,
            angle_decimals: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "unit", content = "value", rename_all = "snake_case")]
pub enum AnnotationMeasurement {
    Metres(f64),
    Degrees(f64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAnchor {
    #[default]
    LeftBottom,
    Center,
    /// Right end of the baseline; used by right-aligned table cells.
    RightBottom,
}
impl TextAnchor {
    pub fn is_left_bottom(&self) -> bool {
        *self == Self::LeftBottom
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TextRun {
    pub position: Point,
    pub text: String,
    pub height: f64,
    pub angle_degrees: f64,
    pub width_factor: f64,
    #[serde(default, skip_serializing_if = "TextAnchor::is_left_bottom")]
    pub anchor: TextAnchor,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AnnotationSnapshot {
    pub plan_paths: Vec<Vec<Point>>,
    pub text_runs: Vec<TextRun>,
    pub edit_nodes: Vec<Point>,
    pub measurement: Option<AnnotationMeasurement>,
}
fn valid_point(p: Point) -> bool {
    p.finite() && p.x.abs() < WORLD_LIMIT_M && p.y.abs() < WORLD_LIMIT_M
}
fn valid_angle(angle: f64) -> bool {
    angle.is_finite() && angle.abs() <= 360_000.
}
fn valid_size(size: f64) -> bool {
    size.is_finite() && (0.0001..=100.).contains(&size)
}
fn unit(degrees: f64) -> Point {
    let (s, c) = degrees.rem_euclid(360.).to_radians().sin_cos();
    Point::new(c, s)
}
fn plus(p: Point, u: Point, distance: f64) -> Point {
    Point::new(p.x + u.x * distance, p.y + u.y * distance)
}
fn left(u: Point) -> Point {
    Point::new(-u.y, u.x)
}
fn edge(paths: &mut Vec<Vec<Point>>, a: Point, b: Point) {
    if a.distance(b) >= MIN_LENGTH_M {
        paths.push(vec![a, b]);
    }
}
fn arrow(paths: &mut Vec<Vec<Point>>, tip: Point, inward: Point, size: f64) {
    let base = plus(tip, inward, size);
    let v = left(inward);
    paths.push(vec![
        plus(base, v, size * 0.4),
        tip,
        plus(base, v, -size * 0.4),
    ]);
}
fn decimal(value: f64, precision: u8, signed: bool) -> String {
    // Avoid displaying negative zero when a signed elevation rounds to zero.
    let value = if value.abs() < 0.5 * 10_f64.powi(-i32::from(precision)) {
        0.
    } else {
        value
    };
    if signed {
        format!("{value:+.*}", precision as usize)
    } else {
        format!("{value:.*}", precision as usize)
    }
}

impl AnnotationSpec {
    pub fn kind_name(&self) -> &'static str {
        match self.geometry {
            AnnotationGeometry::Linear { .. } => "Dimension",
            AnnotationGeometry::Level { .. } => "Level Dimension",
            AnnotationGeometry::Radial { .. } => "Radial Dimension",
            AnnotationGeometry::Angular { .. } => "Angle Dimension",
            AnnotationGeometry::Label { .. } => "Label",
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.mode == AnnotationMode::Associative {
            match &self.geometry {
                AnnotationGeometry::Linear { source, .. } => {
                    let source = source.ok_or("Associative annotations need two source anchors")?;
                    if source[0] == source[1] {
                        return Err("Associative anchors must differ".into());
                    }
                }
                _ => return Err("Associative annotations are linear-only in this slice".into()),
            }
        } else if matches!(
            &self.geometry,
            AnnotationGeometry::Linear {
                source: Some(_),
                ..
            }
        ) {
            return Err("Static linear annotations cannot carry source anchors".into());
        }
        self.derive().map(|_| ())
    }
    pub fn derive(&self) -> Result<AnnotationSnapshot, String> {
        if !valid_size(self.text_height_m)
            || !valid_size(self.marker_size_m)
            || self.length_decimals > 6
            || self.angle_decimals > 6
        {
            return Err(
                "Annotation text/marker sizes must be 0.0001..100 m and decimals 0..6".into(),
            );
        }
        let mut result = AnnotationSnapshot {
            plan_paths: vec![],
            text_runs: vec![],
            edit_nodes: vec![],
            measurement: None,
        };
        let marker = self.marker_size_m;
        let height = self.text_height_m;
        let (position, text, text_angle) = match &self.geometry {
            AnnotationGeometry::Linear {
                start,
                end,
                axis_degrees,
                offset_m,
                ..
            } => {
                if !valid_point(*start)
                    || !valid_point(*end)
                    || !valid_angle(*axis_degrees)
                    || !offset_m.is_finite()
                    || offset_m.abs() >= WORLD_LIMIT_M
                    || start.distance(*end) < MIN_LENGTH_M
                {
                    return Err("Invalid linear dimension coordinates, axis or offset".into());
                }
                let u = unit(*axis_degrees);
                let v = left(u);
                let projection = (end.x - start.x) * u.x + (end.y - start.y) * u.y;
                if !projection.is_finite() || projection.abs() < MIN_LENGTH_M {
                    return Err("Linear dimension projection is degenerate".into());
                }
                let a = plus(*start, v, *offset_m);
                let b = plus(a, u, projection);
                edge(&mut result.plan_paths, *start, a);
                edge(&mut result.plan_paths, *end, b);
                edge(&mut result.plan_paths, a, b);
                let toward = Point::new(u.x * projection.signum(), u.y * projection.signum());
                arrow(&mut result.plan_paths, a, toward, marker);
                arrow(
                    &mut result.plan_paths,
                    b,
                    Point::new(-toward.x, -toward.y),
                    marker,
                );
                result.edit_nodes = vec![*start, *end, a, b];
                result.measurement = Some(AnnotationMeasurement::Metres(projection.abs()));
                (
                    plus(plus(a, u, projection * 0.5), v, height * 0.5),
                    format!(
                        "{} m",
                        decimal(projection.abs(), self.length_decimals, false)
                    ),
                    axis_degrees.rem_euclid(360.),
                )
            }
            AnnotationGeometry::Level {
                position,
                elevation_m,
                datum_m,
            } => {
                if !valid_point(*position)
                    || !elevation_m.is_finite()
                    || !datum_m.is_finite()
                    || elevation_m.abs() >= WORLD_LIMIT_M
                    || datum_m.abs() >= WORLD_LIMIT_M
                {
                    return Err("Invalid static elevation or datum".into());
                }
                let value = elevation_m - datum_m;
                result.plan_paths.push(vec![
                    *position,
                    plus(*position, Point::new(-1., 1.), marker),
                    plus(*position, Point::new(1., 1.), marker),
                    *position,
                ]);
                edge(
                    &mut result.plan_paths,
                    plus(*position, Point::new(-1., 0.), marker * 1.5),
                    plus(*position, Point::new(1., 0.), marker * 1.5),
                );
                result.edit_nodes = vec![*position];
                result.measurement = Some(AnnotationMeasurement::Metres(value));
                (
                    plus(*position, Point::new(1., 1.), marker * 2.),
                    format!("{} m", decimal(value, self.length_decimals, true)),
                    0.,
                )
            }
            AnnotationGeometry::Radial {
                center,
                radius_m,
                angle_degrees,
            } => {
                if !valid_point(*center)
                    || !radius_m.is_finite()
                    || *radius_m < MIN_LENGTH_M
                    || *radius_m >= WORLD_LIMIT_M
                    || !valid_angle(*angle_degrees)
                {
                    return Err("Invalid static radial dimension".into());
                }
                let u = unit(*angle_degrees);
                let end = plus(*center, u, *radius_m);
                edge(&mut result.plan_paths, *center, end);
                arrow(&mut result.plan_paths, end, Point::new(-u.x, -u.y), marker);
                result.edit_nodes = vec![*center, end];
                result.measurement = Some(AnnotationMeasurement::Metres(*radius_m));
                (
                    plus(plus(*center, u, *radius_m * 0.5), left(u), height * 0.5),
                    format!("R {} m", decimal(*radius_m, self.length_decimals, false)),
                    angle_degrees.rem_euclid(360.),
                )
            }
            AnnotationGeometry::Angular {
                center,
                start_angle_degrees,
                end_angle_degrees,
                clockwise,
                arc_radius_m,
            } => {
                if !valid_point(*center)
                    || !valid_angle(*start_angle_degrees)
                    || !valid_angle(*end_angle_degrees)
                    || !arc_radius_m.is_finite()
                    || *arc_radius_m < MIN_LENGTH_M
                    || *arc_radius_m >= WORLD_LIMIT_M
                {
                    return Err("Invalid static angular dimension".into());
                }
                let sign = if *clockwise { -1. } else { 1. };
                let sweep = ((end_angle_degrees - start_angle_degrees) * sign).rem_euclid(360.);
                if sweep < 1e-6
                    || 360. - sweep < 1e-6
                    || sweep.to_radians() * arc_radius_m < MIN_LENGTH_M
                {
                    return Err("Angular dimension rays or arc are degenerate".into());
                }
                let a = unit(*start_angle_degrees);
                let b = unit(*end_angle_degrees);
                let first = plus(*center, a, *arc_radius_m);
                let last = plus(*center, b, *arc_radius_m);
                edge(
                    &mut result.plan_paths,
                    *center,
                    plus(*center, a, arc_radius_m + marker),
                );
                edge(
                    &mut result.plan_paths,
                    *center,
                    plus(*center, b, arc_radius_m + marker),
                );
                let steps = (sweep / 5.).ceil().max(2.) as usize;
                result.plan_paths.push(
                    (0..=steps)
                        .map(|i| {
                            plus(
                                *center,
                                unit(start_angle_degrees + sign * sweep * i as f64 / steps as f64),
                                *arc_radius_m,
                            )
                        })
                        .collect(),
                );
                arrow(
                    &mut result.plan_paths,
                    first,
                    Point::new(-a.y * sign, a.x * sign),
                    marker,
                );
                arrow(
                    &mut result.plan_paths,
                    last,
                    Point::new(b.y * sign, -b.x * sign),
                    marker,
                );
                result.edit_nodes = vec![*center, first, last];
                result.measurement = Some(AnnotationMeasurement::Degrees(sweep));
                (
                    plus(
                        *center,
                        unit(start_angle_degrees + sign * sweep * 0.5),
                        arc_radius_m + height,
                    ),
                    format!("{}°", decimal(sweep, self.angle_decimals, false)),
                    0.,
                )
            }
            AnnotationGeometry::Label {
                position,
                anchor,
                text,
            } => {
                if !valid_point(*position)
                    || !valid_point(*anchor)
                    || text.trim().is_empty()
                    || text.len() > MAX_TEXT_BYTES
                    || text.chars().any(|c| c.is_control() && c != '\n')
                {
                    return Err("Label needs finite points and 1..4096 bytes of nonblank text without control characters".into());
                }
                let length = anchor.distance(*position);
                if length >= MIN_LENGTH_M {
                    edge(&mut result.plan_paths, *anchor, *position);
                    arrow(
                        &mut result.plan_paths,
                        *anchor,
                        Point::new(
                            (position.x - anchor.x) / length,
                            (position.y - anchor.y) / length,
                        ),
                        marker,
                    );
                }
                result.edit_nodes = vec![*position, *anchor];
                (*position, text.clone(), 0.)
            }
        };
        result.text_runs.push(TextRun {
            position,
            text,
            height,
            angle_degrees: text_angle,
            width_factor: 1.,
            anchor: TextAnchor::LeftBottom,
        });
        if result.plan_paths.iter().map(Vec::len).sum::<usize>() > MAX_DERIVED_POINTS
            || result
                .plan_paths
                .iter()
                .flatten()
                .chain(&result.edit_nodes)
                .any(|p| !valid_point(*p))
            || result
                .text_runs
                .iter()
                .any(|t| !valid_point(t.position) || !t.angle_degrees.is_finite())
        {
            return Err("Derived annotation exceeds point count or model coordinate limits".into());
        }
        Ok(result)
    }

    /// Infallible legacy adapter: invalid input remains visible to the enclosing transaction validator.
    pub fn translate_unchecked(&mut self, offset: Point) {
        let translate = |p: &mut Point| {
            p.x += offset.x;
            p.y += offset.y;
        };
        match &mut self.geometry {
            AnnotationGeometry::Linear { start, end, .. } => {
                translate(start);
                translate(end);
            }
            AnnotationGeometry::Level { position, .. } => translate(position),
            AnnotationGeometry::Radial { center, .. }
            | AnnotationGeometry::Angular { center, .. } => translate(center),
            AnnotationGeometry::Label {
                position, anchor, ..
            } => {
                translate(position);
                translate(anchor);
            }
        }
    }

    /// XY similarity transform. Explicit elevation/datum are vertical values
    /// and remain unchanged. Level/label text stays readable and horizontal.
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
            || !valid_angle(angle_degrees)
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("Invalid annotation similarity transform".into());
        }
        let u = unit(angle_degrees);
        let f = |p: Point| {
            let x = (p.x - origin.x) * scale * if mirror { -1. } else { 1. };
            let y = (p.y - origin.y) * scale;
            Point::new(
                origin.x + x * u.x - y * u.y + offset.x,
                origin.y + x * u.y + y * u.x + offset.y,
            )
        };
        let angle = |a: f64| (if mirror { 180. - a } else { a } + angle_degrees).rem_euclid(360.);
        let mut next = self.clone();
        next.text_height_m *= scale;
        next.marker_size_m *= scale;
        match &mut next.geometry {
            AnnotationGeometry::Linear {
                start,
                end,
                axis_degrees,
                offset_m,
                ..
            } => {
                *start = f(*start);
                *end = f(*end);
                *axis_degrees = angle(*axis_degrees);
                *offset_m *= scale * if mirror { -1. } else { 1. };
            }
            AnnotationGeometry::Level { position, .. } => *position = f(*position),
            AnnotationGeometry::Radial {
                center,
                radius_m,
                angle_degrees,
            } => {
                *center = f(*center);
                *radius_m *= scale;
                *angle_degrees = angle(*angle_degrees);
            }
            AnnotationGeometry::Angular {
                center,
                start_angle_degrees,
                end_angle_degrees,
                clockwise,
                arc_radius_m,
            } => {
                *center = f(*center);
                *start_angle_degrees = angle(*start_angle_degrees);
                *end_angle_degrees = angle(*end_angle_degrees);
                *arc_radius_m *= scale;
                if mirror {
                    *clockwise = !*clockwise;
                }
            }
            AnnotationGeometry::Label {
                position, anchor, ..
            } => {
                *position = f(*position);
                *anchor = f(*anchor);
            }
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn spec(geometry: AnnotationGeometry) -> AnnotationSpec {
        AnnotationSpec {
            geometry,
            ..Default::default()
        }
    }
    fn value(spec: &AnnotationSpec) -> f64 {
        match spec.derive().unwrap().measurement.unwrap() {
            AnnotationMeasurement::Metres(v) | AnnotationMeasurement::Degrees(v) => v,
        }
    }
    #[test]
    fn static_linear_dimensions_measure_projection_not_diagonal() {
        for (axis, expected) in [
            (0., 3.),
            (90., 4.),
            (4_f64.atan2(3.).to_degrees(), 5.),
            (180., 3.),
        ] {
            let s = spec(AnnotationGeometry::Linear {
                start: Point::default(),
                end: Point::new(3., 4.),
                axis_degrees: axis,
                offset_m: -1.,
                source: None,
            });
            assert!((value(&s) - expected).abs() < 1e-10);
            assert_eq!(
                s.derive().unwrap().text_runs[0].text,
                format!("{expected:.3} m")
            );
        }
    }
    #[test]
    fn static_elevation_preserves_sign_and_radial_text_is_derived() {
        let mut s = spec(AnnotationGeometry::Level {
            position: Point::default(),
            elevation_m: 1.,
            datum_m: 3.5,
        });
        assert_eq!(value(&s), -2.5);
        assert_eq!(s.derive().unwrap().text_runs[0].text, "-2.500 m");
        s.transform(Point::default(), 90., 2., true, Point::new(3., 4.))
            .unwrap();
        assert_eq!(value(&s), -2.5);
        let s = spec(AnnotationGeometry::Radial {
            center: Point::default(),
            radius_m: 3.,
            angle_degrees: 30.,
        });
        assert_eq!(value(&s), 3.);
        assert_eq!(s.derive().unwrap().text_runs[0].text, "R 3.000 m");
    }
    #[test]
    fn directed_angles_cross_zero_and_preserve_sweep_under_reflection() {
        for (clockwise, expected) in [(false, 20.), (true, 340.)] {
            let mut s = spec(AnnotationGeometry::Angular {
                center: Point::default(),
                start_angle_degrees: 350.,
                end_angle_degrees: 10.,
                clockwise,
                arc_radius_m: 2.,
            });
            assert_eq!(value(&s), expected);
            s.transform(Point::default(), 25., 2., true, Point::new(4., 1.))
                .unwrap();
            assert!((value(&s) - expected).abs() < 1e-9);
        }
    }
    #[test]
    fn annotation_transforms_keep_linear_offset_side_and_label_leader() {
        let mut s = AnnotationSpec::default();
        let before = s.derive().unwrap();
        s.transform(Point::default(), 90., 2., true, Point::new(1., 2.))
            .unwrap();
        let after = s.derive().unwrap();
        assert_eq!(value(&s), 6.);
        for (a, b) in before.edit_nodes.iter().zip(after.edit_nodes.iter()) {
            assert!((b.x - (1. - 2. * a.y)).abs() < 1e-9);
            assert!((b.y - (2. - 2. * a.x)).abs() < 1e-9);
        }
        let mut label = spec(AnnotationGeometry::Label {
            position: Point::new(1., 1.),
            anchor: Point::new(1., 1.),
            text: "说明".into(),
        });
        assert!(label.derive().unwrap().plan_paths.is_empty());
        label.translate_unchecked(Point::new(2., -1.));
        assert_eq!(
            label.derive().unwrap().text_runs[0].position,
            Point::new(3., 0.)
        );
        assert!(label.derive().unwrap().measurement.is_none());
    }
    #[test]
    fn invalid_annotations_and_unknown_fields_refuse_without_mutation() {
        for geometry in [
            AnnotationGeometry::Linear {
                start: Point::default(),
                end: Point::new(0., 3.),
                axis_degrees: 0.,
                offset_m: 1.,
                source: None,
            },
            AnnotationGeometry::Angular {
                center: Point::default(),
                start_angle_degrees: 0.,
                end_angle_degrees: 360.,
                clockwise: false,
                arc_radius_m: 2.,
            },
            AnnotationGeometry::Radial {
                center: Point::default(),
                radius_m: 0.,
                angle_degrees: 0.,
            },
            AnnotationGeometry::Level {
                position: Point::default(),
                elevation_m: f64::NAN,
                datum_m: 0.,
            },
            AnnotationGeometry::Label {
                position: Point::default(),
                anchor: Point::default(),
                text: " ".into(),
            },
        ] {
            assert!(spec(geometry).validate().is_err());
        }
        let mut s = AnnotationSpec::default();
        let before = s.clone();
        assert!(
            s.transform(Point::default(), 0., -1., false, Point::default())
                .is_err()
        );
        assert_eq!(s, before);
        s.length_decimals = 7;
        assert!(s.validate().is_err());
        let mut wire = serde_json::to_value(&before).unwrap();
        wire["geometry"]["text_override"] = serde_json::json!("5m");
        assert!(serde_json::from_value::<AnnotationSpec>(wire).is_err());
        let mut wire = serde_json::to_value(&before).unwrap();
        wire["geometry"]["start"]["z"] = serde_json::json!(1);
        assert!(serde_json::from_value::<AnnotationSpec>(wire).is_err());
    }
}

/// Element ids referenced by an associative linear dimension, if any.
pub fn associative_hosts(spec: &AnnotationSpec) -> Option<Vec<u64>> {
    let AnnotationGeometry::Linear { source, .. } = &spec.geometry else {
        return None;
    };
    source.map(|sources| sources.iter().map(|s| s.element).collect())
}

pub fn is_associative(spec: &AnnotationSpec) -> bool {
    spec.mode == AnnotationMode::Associative
}

/// Resolve associative linear endpoints live from host wall reference lines.
/// Derive, readback and detach paths use this; `derive()` stays static.
pub fn resolve_linear_source(
    project: &Project,
    spec: &AnnotationSpec,
) -> Result<Option<[Point; 2]>, String> {
    let AnnotationGeometry::Linear { source, .. } = &spec.geometry else {
        return Ok(None);
    };
    let Some(source) = source else {
        return Ok(None);
    };
    let mut points = [Point::new(0., 0.); 2];
    for (slot, anchor) in points.iter_mut().zip(source.iter()) {
        let host = project
            .elements
            .iter()
            .find(|e| e.id == anchor.element)
            .ok_or_else(|| format!("Associative source element {} is missing", anchor.element))?;
        let (start, end) = crate::geometry::wall_reference_line(host)
            .ok_or("Associative source element must be a wall")?;
        *slot = match anchor.anchor {
            DimensionAnchor::Start => start,
            DimensionAnchor::End => end,
        };
    }
    Ok(Some(points))
}

/// A derive-time view of the spec with associative endpoints substituted; the
/// stored spec itself is never mutated by resolution.
pub fn associative_view(
    project: &Project,
    spec: &AnnotationSpec,
) -> Result<AnnotationSpec, String> {
    let Some(points) = resolve_linear_source(project, spec)? else {
        return Ok(spec.clone());
    };
    let mut view = spec.clone();
    if let AnnotationGeometry::Linear { start, end, .. } = &mut view.geometry {
        *start = points[0];
        *end = points[1];
    }
    Ok(view)
}

/// Bind a linear dimension to one wall's reference endpoints; the stored
/// start/end mirror the current host geometry so a later detach freezes the
/// right values even if the host moves before the draft is applied.
pub fn bind_linear(spec: &mut AnnotationSpec, element: u64, points: [Point; 2]) {
    if let AnnotationGeometry::Linear {
        start, end, source, ..
    } = &mut spec.geometry
    {
        *start = points[0];
        *end = points[1];
        *source = Some([
            DimensionSource {
                element,
                anchor: DimensionAnchor::Start,
            },
            DimensionSource {
                element,
                anchor: DimensionAnchor::End,
            },
        ]);
    }
    spec.mode = AnnotationMode::Associative;
}

/// Explicit detach: clear the source and freeze the last resolved endpoints
/// as static authored values (used when a host wall is deleted).
pub fn detach_linear(spec: &mut AnnotationSpec, points: [Point; 2]) {
    if let AnnotationGeometry::Linear {
        start, end, source, ..
    } = &mut spec.geometry
    {
        *start = points[0];
        *end = points[1];
        *source = None;
    }
    spec.mode = AnnotationMode::Static;
}

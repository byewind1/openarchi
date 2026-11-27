//! Typed toolbox inputs lowered to the existing authoritative drafting model.
//! No project state, rendering approximation or independent transaction lives here.
use super::{Geometry, points};
use crate::{
    drafting::{DraftingGeometry, DraftingSpec, DraftingStyle},
    model::{ArcSegment, Element, Point, Shape},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub line_rgb: [u8; 3],
    /// Pen width in paper millimetres; independent of model coordinate units.
    pub line_width_mm: f64,
    #[serde(default)]
    pub fill_rgb: Option<[u8; 3]>,
}

pub fn unit_width() -> f64 {
    1.
}

pub fn is_command(name: &str) -> bool {
    matches!(
        name,
        "text"
            | "line"
            | "arc"
            | "circle"
            | "fill"
            | "hotspot"
            | "dimension"
            | "level_dimension"
            | "radial_dimension"
            | "angle_dimension"
            | "label"
            | "spline"
            | "grid_element"
    )
}

/// Infer existing path semantics from exact stored geometry, never a display box.
fn kind(geometry: &DraftingGeometry) -> Option<&'static str> {
    match geometry {
        DraftingGeometry::Spline { .. } => Some("spline"),
        DraftingGeometry::GridElement { .. } => Some("grid_element"),
        DraftingGeometry::Annotation { spec } => Some(annotation_kind(&spec.geometry)),
        DraftingGeometry::Text { .. } => Some("text"),
        DraftingGeometry::Fill { .. } => Some("fill"),
        DraftingGeometry::Point { .. } => Some("hotspot"),
        DraftingGeometry::Path { points, arcs } => {
            if points.len() == 2 {
                if arcs.iter().all(Option::is_none) {
                    return Some("line");
                }
                if arcs.len() == 1 && arcs[0].is_some() {
                    return Some("arc");
                }
            }
            if points.len() < 3 || points.first() != points.last() || arcs.len() + 1 != points.len()
            {
                return None;
            }
            let mut center: Option<Point> = None;
            let mut radius: Option<f64> = None;
            let mut sweep = 0.;
            let mut direction = None;
            for (pair, arc) in points.windows(2).zip(arcs) {
                let arc = (*arc)?;
                let (c, s) = crate::geometry::arc_center_sweep(pair[0], pair[1], arc)?;
                let tolerance = (arc.radius * 1e-8).max(1e-8);
                if center.is_some_and(|old| old.distance(c) > tolerance)
                    || radius.is_some_and(|old| (old - arc.radius).abs() > tolerance)
                    || direction.is_some_and(|old| old != arc.clockwise)
                {
                    return None;
                }
                center = Some(c);
                radius = Some(arc.radius);
                direction = Some(arc.clockwise);
                sweep += s;
            }
            ((sweep.abs() - std::f64::consts::TAU).abs() < 1e-7).then_some("circle")
        }
    }
}

pub(super) fn shape(input: &Geometry, existing: Option<&Element>) -> Result<Shape, String> {
    let prior = match existing {
        Some(Element {
            shape: Shape::Drafting { spec },
            ..
        }) => {
            if kind(&spec.geometry) != Some(input.name()) {
                return Err("Update cannot change the drafting tool subtype".into());
            }
            Some(spec)
        }
        Some(_) => return Err("Update cannot change the native element type".into()),
        None => None,
    };
    let (geometry, style) = match input {
        Geometry::GridElement { spec, style } => {
            spec.validate()?;
            (DraftingGeometry::GridElement { spec: spec.clone() }, style)
        }
        Geometry::Spline { spec, style } => {
            // Structural validation alone does not guarantee the bounded display
            // derivation succeeds. Refuse over-budget geometry before preparing.
            spec.snapshot()?;
            (DraftingGeometry::Spline { spec: spec.clone() }, style)
        }
        Geometry::Dimension { spec, style }
        | Geometry::LevelDimension { spec, style }
        | Geometry::RadialDimension { spec, style }
        | Geometry::AngleDimension { spec, style }
        | Geometry::Label { spec, style } => {
            if annotation_kind(&spec.geometry) != input.name() {
                return Err("Annotation command requires its exact geometry kind".into());
            }
            spec.validate()?;
            (DraftingGeometry::Annotation { spec: spec.clone() }, style)
        }
        Geometry::Text {
            position,
            text,
            height,
            angle_degrees,
            width_factor,
            style,
        } => (
            DraftingGeometry::Text {
                position: (*position).into(),
                text: text.clone(),
                height: *height,
                angle_degrees: *angle_degrees,
                width_factor: *width_factor,
            },
            style,
        ),
        Geometry::Line { start, end, style } => {
            let start: Point = (*start).into();
            let end: Point = (*end).into();
            if start.distance(end) < crate::drafting::MINIMUM_EDGE_M {
                return Err("Line endpoints must be distinct".into());
            }
            (
                DraftingGeometry::Path {
                    points: vec![start, end],
                    arcs: Vec::new(),
                },
                style,
            )
        }
        Geometry::Arc {
            center,
            radius,
            start_angle_degrees,
            sweep_degrees,
            style,
        } => {
            if !radius.is_finite()
                || *radius <= 0.
                || !start_angle_degrees.is_finite()
                || !sweep_degrees.is_finite()
                || *sweep_degrees == 0.
                || sweep_degrees.abs() >= 360.
            {
                return Err(
                    "Arc requires positive radius and a nonzero signed sweep below 360 degrees"
                        .into(),
                );
            }
            let start = start_angle_degrees.rem_euclid(360.);
            let at = |degrees: f64| {
                let (sin, cos) = degrees.to_radians().sin_cos();
                Point::new(center.x + radius * cos, center.y + radius * sin)
            };
            (
                DraftingGeometry::Path {
                    points: vec![at(start), at(start + sweep_degrees)],
                    arcs: vec![Some(ArcSegment {
                        radius: *radius,
                        clockwise: *sweep_degrees < 0.,
                        large_arc: sweep_degrees.abs() > 180.,
                    })],
                },
                style,
            )
        }
        Geometry::Circle {
            center,
            radius,
            style,
        } => {
            if !radius.is_finite() || *radius <= 0. {
                return Err("Circle radius must be finite and positive".into());
            }
            // Four exact quarter arcs. Cardinal coordinates avoid trigonometric closure drift.
            let east = Point::new(center.x + radius, center.y);
            (
                DraftingGeometry::Path {
                    points: vec![
                        east,
                        Point::new(center.x, center.y + radius),
                        Point::new(center.x - radius, center.y),
                        Point::new(center.x, center.y - radius),
                        east,
                    ],
                    arcs: vec![
                        Some(ArcSegment {
                            radius: *radius,
                            clockwise: false,
                            large_arc: false
                        });
                        4
                    ],
                },
                style,
            )
        }
        Geometry::Fill {
            outline,
            holes,
            style,
        } => (
            DraftingGeometry::Fill {
                rings: std::iter::once(points(outline))
                    .chain(holes.iter().map(|ring| points(ring)))
                    .collect(),
            },
            style,
        ),
        Geometry::Hotspot { position, style } => (
            DraftingGeometry::Point {
                position: (*position).into(),
            },
            style,
        ),
        _ => return Err("Not a drafting toolbox command".into()),
    };
    let style = style
        .as_ref()
        .map(|s| DraftingStyle {
            line_rgb: s.line_rgb,
            line_width_mm: s.line_width_mm,
            fill_rgb: s.fill_rgb,
        })
        .or_else(|| prior.map(|p| p.style.clone()))
        .unwrap_or_else(|| DraftingStyle {
            fill_rgb: matches!(input, Geometry::Fill { .. }).then_some([220, 220, 220]),
            ..Default::default()
        });
    if !matches!(input, Geometry::Fill { .. }) && style.fill_rgb.is_some() {
        return Err("Fill colour is only supported by the fill command".into());
    }
    let spec = DraftingSpec {
        geometry,
        style,
        source_identity: prior.and_then(|p| p.source_identity.clone()),
    };
    spec.validate()?;
    Ok(Shape::Drafting { spec })
}

pub(super) fn is_annotation_command(name: &str) -> bool {
    matches!(
        name,
        "dimension" | "level_dimension" | "radial_dimension" | "angle_dimension" | "label"
    )
}
fn annotation_kind(geometry: &crate::annotation::AnnotationGeometry) -> &'static str {
    use crate::annotation::AnnotationGeometry::*;
    match geometry {
        Linear { .. } => "dimension",
        Level { .. } => "level_dimension",
        Radial { .. } => "radial_dimension",
        Angular { .. } => "angle_dimension",
        Label { .. } => "label",
    }
}
fn annotation_schema(generator: &mut schemars::SchemaGenerator, kind: &str) -> schemars::Schema {
    let spec = generator.subschema_for::<crate::annotation::AnnotationSpec>();
    schemars::json_schema!({"allOf":[spec,{"type":"object","properties":{"geometry":{"type":"object","properties":{"kind":{"const":kind}},"required":["kind"]}},"required":["geometry"]}]})
}
pub(super) fn dimension_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
    annotation_schema(g, "linear")
}
pub(super) fn level_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
    annotation_schema(g, "level")
}
pub(super) fn radial_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
    annotation_schema(g, "radial")
}
pub(super) fn angular_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
    annotation_schema(g, "angular")
}
pub(super) fn label_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
    annotation_schema(g, "label")
}

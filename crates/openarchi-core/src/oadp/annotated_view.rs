//! `oa_capture_annotated_view`: read-only semantic review snapshot with
//! high-contrast SVG overlays (room labels/area, grid bubbles, audit error
//! markers, human lock regions, north arrow + scale bar) rendered via
//! `view_snapshot` + `resvg` + bundled Noto Sans SC font.

use crate::governance::{LockOwner, LockTarget, element_xy_bbox};
use crate::model::{Point, Project, Shape};
use crate::oadp::SteeringError;
use crate::oadp::audit::{self, AuditArchitectureParams};
use crate::program::RelationKind;
use crate::view_snapshot::{self, ElevationSide, RenderStyle, View};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const MAX_INLINE_BASE64_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotatedViewType {
    #[default]
    Plan,
    Section,
    Elevation,
    AxonometricCut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotatedOverlay {
    RoomLabelsAndArea,
    GridBubbles,
    AuditErrorMarkers,
    HumanLocks,
    NorthArrowScale,
    FlowArrows,
    SiteEnvelope,
    DaylightDepth,
    StructuralSkeleton,
}

impl AnnotatedOverlay {
    pub fn all() -> Vec<Self> {
        vec![
            Self::RoomLabelsAndArea,
            Self::GridBubbles,
            Self::AuditErrorMarkers,
            Self::HumanLocks,
            Self::NorthArrowScale,
            Self::FlowArrows,
            Self::SiteEnvelope,
            Self::DaylightDepth,
            Self::StructuralSkeleton,
        ]
    }

    fn is_plan_2d_overlay(self) -> bool {
        !matches!(self, Self::NorthArrowScale)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureAnnotatedViewParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    #[serde(default)]
    pub view_type: AnnotatedViewType,
    #[serde(default)]
    pub story: Option<u32>,
    #[serde(default)]
    pub elevation_side: Option<ElevationSide>,
    #[serde(default)]
    pub crop_to_entities: Option<Vec<String>>,
    #[serde(default)]
    pub overlays: Option<Vec<AnnotatedOverlay>>,
    #[serde(default)]
    pub resolution: Option<String>,
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default)]
    pub include_base64: bool,
}

fn parse_resolution(raw: Option<&str>) -> Result<u32, SteeringError> {
    let Some(text) = raw else {
        return Ok(1024);
    };
    let text = text.trim().to_lowercase();
    let w = if let Some((lhs, _)) = text.split_once('x') {
        lhs.trim().parse::<u32>()
    } else {
        text.parse::<u32>()
    }
    .map_err(|_| {
        SteeringError::new(
            "INVALID_RESOLUTION",
            format!("Invalid resolution {text:?}; expected e.g. '1024x1024'"),
            "Pass 'WxH' with width in 320..=2000",
        )
    })?;
    if !(view_snapshot::MIN_MAX_WIDTH..=view_snapshot::MAX_MAX_WIDTH).contains(&w) {
        return Err(SteeringError::new(
            "INVALID_RESOLUTION",
            format!(
                "Resolution width {w} must be in {}..={}",
                view_snapshot::MIN_MAX_WIDTH,
                view_snapshot::MAX_MAX_WIDTH
            ),
            "Use a width between 320 and 2000 pixels (default 1024x1024)",
        ));
    }
    Ok(w)
}

fn model_xy_bounds(project: &Project, story: u32) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for el in &project.elements {
        if el.story != story {
            continue;
        }
        if let Some(b) = element_xy_bbox(project, el, None) {
            min_x = min_x.min(b[0]);
            min_y = min_y.min(b[1]);
            max_x = max_x.max(b[2]);
            max_y = max_y.max(b[3]);
        }
    }
    if !min_x.is_finite() {
        for el in &project.elements {
            if let Some(b) = element_xy_bbox(project, el, None) {
                min_x = min_x.min(b[0]);
                min_y = min_y.min(b[1]);
                max_x = max_x.max(b[2]);
                max_y = max_y.max(b[3]);
            }
        }
    }
    if !min_x.is_finite() {
        return [0.0, 0.0, 10.0, 10.0];
    }
    [min_x, min_y, max_x.max(min_x + 1.0), max_y.max(min_y + 1.0)]
}

fn resolve_crop_bounds(project: &Project, tokens: &[String]) -> Result<[f64; 4], SteeringError> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut matched = 0usize;

    for raw in tokens {
        let token = raw.trim();
        let stripped = token
            .strip_prefix("zone:")
            .or_else(|| token.strip_prefix("element:"))
            .or_else(|| token.strip_prefix("program:"))
            .unwrap_or(token);
        let parsed_id = stripped.parse::<u64>().ok();
        let mut found = false;
        for el in &project.elements {
            let key_hit = el.semantic_key.as_deref() == Some(token)
                || el.semantic_key.as_deref() == Some(stripped)
                || el.name.eq_ignore_ascii_case(stripped)
                || parsed_id.is_some_and(|id| id == el.id);
            if key_hit && let Some(b) = element_xy_bbox(project, el, None) {
                min_x = min_x.min(b[0]);
                min_y = min_y.min(b[1]);
                max_x = max_x.max(b[2]);
                max_y = max_y.max(b[3]);
                found = true;
                matched += 1;
            }
        }
        if !found {
            for lock in &project.design_locks.locks {
                if lock.lock_id == token || lock.lock_id == stripped {
                    if let LockTarget::Region { polygon, .. } = &lock.target {
                        for p in polygon {
                            min_x = min_x.min(p[0]);
                            min_y = min_y.min(p[1]);
                            max_x = max_x.max(p[0]);
                            max_y = max_y.max(p[1]);
                        }
                        matched += 1;
                    }
                }
            }
        }
    }
    if matched == 0 || !min_x.is_finite() {
        return Err(SteeringError::new(
            "CROP_ENTITY_NOT_FOUND",
            format!("None of crop_to_entities {tokens:?} matched project elements or locks"),
            "Use semantic keys from oa_inspect_design_context or numeric element ids",
        )
        .with_entities(tokens.to_vec()));
    }
    let span_x = (max_x - min_x).max(2.0);
    let span_y = (max_y - min_y).max(2.0);
    let margin = (span_x.max(span_y) * 0.2).max(1.5);
    Ok([
        min_x - margin,
        min_y - margin,
        max_x + margin,
        max_y + margin,
    ])
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn map_world_to_px(p: [f64; 2], bounds: [f64; 4], width: f64, height: f64) -> (f64, f64) {
    let pad_x = width * 0.08;
    let pad_y = height * 0.08;
    let draw_w = (width - 2.0 * pad_x).max(1.0);
    let draw_h = (height - 2.0 * pad_y).max(1.0);
    let span_x = (bounds[2] - bounds[0]).max(1e-4);
    let span_y = (bounds[3] - bounds[1]).max(1e-4);
    let scale = (draw_w / span_x).min(draw_h / span_y);
    let ox = pad_x + 0.5 * (draw_w - span_x * scale);
    let oy = pad_y + 0.5 * (draw_h - span_y * scale);
    let px = ox + (p[0] - bounds[0]) * scale;
    let py = oy + (bounds[3] - p[1]) * scale;
    (px, py)
}

fn estimate_text_width_px(text: &str, font_size: f64) -> f64 {
    text.chars()
        .map(|ch| {
            if !ch.is_ascii() {
                font_size * 1.05
            } else if ch.is_ascii_uppercase() || ch == '_' || ch == '-' || ch == ':' {
                font_size * 0.68
            } else {
                font_size * 0.60
            }
        })
        .sum()
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn capture_annotated_view(
    project: &Project,
    revision: u64,
    params: &CaptureAnnotatedViewParams,
) -> Result<Value, SteeringError> {
    if params.output_path.is_none() && !params.include_base64 {
        return Err(SteeringError::new(
            "OUTPUT_REQUIRED",
            "Provide output_path (absolute .png) or set include_base64=true",
            "Pass output_path:'/tmp/view.png' and/or include_base64:true",
        ));
    }
    let max_width = parse_resolution(params.resolution.as_deref())?;
    let story = params.story.unwrap_or(0);
    let requested_overlays: BTreeSet<AnnotatedOverlay> = params
        .overlays
        .clone()
        .unwrap_or_else(AnnotatedOverlay::all)
        .into_iter()
        .collect();
    let is_plan = params.view_type == AnnotatedViewType::Plan;
    let mut applied_overlays: BTreeSet<AnnotatedOverlay> = BTreeSet::new();
    let mut skipped_2d_overlays: Vec<AnnotatedOverlay> = Vec::new();
    for ov in requested_overlays {
        if !is_plan && ov.is_plan_2d_overlay() {
            skipped_2d_overlays.push(ov);
        } else {
            applied_overlays.insert(ov);
        }
    }

    let world_bounds = match &params.crop_to_entities {
        Some(list) if !list.is_empty() => resolve_crop_bounds(project, list)?,
        _ => model_xy_bounds(project, story),
    };
    let crop_opt = params
        .crop_to_entities
        .as_ref()
        .is_some_and(|l| !l.is_empty())
        .then_some(world_bounds);
    let elevation_side = params.elevation_side.unwrap_or(ElevationSide::South);

    let (view, style) = match params.view_type {
        AnnotatedViewType::Plan => (
            View::Plan {
                story,
                crop_m: crop_opt,
                scale: None,
            },
            RenderStyle::Line,
        ),
        AnnotatedViewType::AxonometricCut => (
            View::CutawayAxon {
                story,
                cut_offset_m: Some(1.2),
                floor_offset_m: Some(-0.25),
                view_direction: None,
                crop_m: crop_opt,
                scale: None,
            },
            RenderStyle::Shaded,
        ),
        AnnotatedViewType::Elevation => (
            View::Elevation {
                side: elevation_side,
                scale: None,
            },
            RenderStyle::Shaded,
        ),
        AnnotatedViewType::Section => {
            let cy = 0.5 * (world_bounds[1] + world_bounds[3]);
            let z_lo = project.elevation(story) - 0.5;
            let z_hi = project.elevation(story) + 4.5;
            (
                View::Section {
                    start: Point::new(world_bounds[0], cy),
                    end: Point::new(world_bounds[2], cy),
                    look_side: crate::viewpoint_projections::LookSide::Left,
                    depth_m: ((world_bounds[3] - world_bounds[1]) * 0.5).max(4.0),
                    z_min_m: z_lo,
                    z_max_m: z_hi,
                    scale: None,
                },
                RenderStyle::Line,
            )
        }
    };

    let (width, height, mut rgba, plan_scale, plan_crop_m, warnings) =
        view_snapshot::render_base_preview(project, &view, style, max_width, false).map_err(
            |e| {
                SteeringError::new(
                    e.code,
                    e.message,
                    "Adjust view_type/story/crop_to_entities and retry",
                )
            },
        )?;

    let w_f = width as f64;
    let h_f = height as f64;
    let orientation_deg = project.plan_options.orientation_degrees;
    let project_world_to_px = |p: [f64; 2]| -> (f64, f64) {
        if is_plan && let (Some(crop_m), Some(scale)) = (plan_crop_m, plan_scale) {
            let vp = crate::publication::project_to_view(Point::new(p[0], p[1]), orientation_deg);
            let f = 1000.0 / f64::from(scale);
            let mm_x = 210.0 + (vp[0] - 0.5 * (crop_m[0] + crop_m[2])) * f;
            let mm_y = 148.5 - (vp[1] - 0.5 * (crop_m[1] + crop_m[3])) * f;
            (mm_x * (w_f / 420.0), mm_y * (h_f / 297.0))
        } else {
            map_world_to_px(p, world_bounds, w_f, h_f)
        }
    };
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">"
    );
    let mut room_labels_drawn = 0usize;
    let mut grid_bubbles_drawn = 0usize;
    let mut error_markers_drawn = 0usize;
    let mut lock_overlays_drawn = 0usize;
    let mut flow_arrows_drawn = 0usize;
    let mut site_envelope_drawn = 0usize;
    let mut daylight_depth_drawn = 0usize;
    let mut structural_skeleton_drawn = 0usize;

    // 0. site_envelope overlay (plot redline + buildable setback dashed line)
    if is_plan && applied_overlays.contains(&AnnotatedOverlay::SiteEnvelope) {
        if let Some(sc) = &project.site_constraints {
            if sc.plot_polygon.len() >= 3 {
                let pts: Vec<String> = sc
                    .plot_polygon
                    .iter()
                    .map(|p| {
                        let (px, py) = project_world_to_px(*p);
                        format!("{px:.1},{py:.1}")
                    })
                    .collect();
                svg.push_str(&format!(
                    "<polygon points=\"{}\" fill=\"none\" stroke=\"#dc2626\" stroke-width=\"2.4\" stroke-dasharray=\"10,5\"/>",
                    pts.join(" ")
                ));
                site_envelope_drawn += 1;
            }
            if let Ok(env) = sc.derive_buildable_envelope()
                && env.buildable_footprint.len() >= 3
            {
                let pts: Vec<String> = env
                    .buildable_footprint
                    .iter()
                    .map(|p| {
                        let (px, py) = project_world_to_px(*p);
                        format!("{px:.1},{py:.1}")
                    })
                    .collect();
                svg.push_str(&format!(
                    "<polygon points=\"{}\" fill=\"#0284c7\" fill-opacity=\"0.05\" stroke=\"#0284c7\" stroke-width=\"2.0\" stroke-dasharray=\"6,4\"/>",
                    pts.join(" ")
                ));
                site_envelope_drawn += 1;
            }
        } else if let Some(boundary) = &project.site.boundary
            && boundary.imported_outline_m.len() >= 3
        {
            let pts: Vec<String> = boundary
                .imported_outline_m
                .iter()
                .map(|p| {
                    let (px, py) = project_world_to_px(*p);
                    format!("{px:.1},{py:.1}")
                })
                .collect();
            svg.push_str(&format!(
                "<polygon points=\"{}\" fill=\"none\" stroke=\"#dc2626\" stroke-width=\"2.4\" stroke-dasharray=\"10,5\"/>",
                pts.join(" ")
            ));
            site_envelope_drawn += 1;
        }
    }

    // 0b. daylight_depth overlay (lit/deep/dark zone tinting + opening markers)
    if is_plan && applied_overlays.contains(&AnnotatedOverlay::DaylightDepth) {
        let mut daylight_pts: Vec<[f64; 2]> = Vec::new();
        for el in &project.elements {
            match &el.shape {
                Shape::Opening {
                    host_wall,
                    kind: crate::model::OpeningKind::Window | crate::model::OpeningKind::Void,
                    offset,
                    ..
                } if el.story == story => {
                    if let Some(host) = project.elements.iter().find(|e| e.id == *host_wall)
                        && let Shape::Wall { start, end, .. } = host.shape
                    {
                        let len = start.distance(end);
                        if len > 1e-6 {
                            let t = offset / len;
                            daylight_pts.push([
                                start.x + (end.x - start.x) * t,
                                start.y + (end.y - start.y) * t,
                            ]);
                        }
                    }
                }
                Shape::CurtainWall { spec } if el.story == story => {
                    daylight_pts.push([
                        0.5 * (spec.start.x + spec.end.x),
                        0.5 * (spec.start.y + spec.end.y),
                    ]);
                }
                Shape::Skylight { spec } if el.story == story || el.story == story + 1 => {
                    daylight_pts.push([spec.center.x, spec.center.y]);
                }
                _ => {}
            }
        }
        let pt_seg_dist = |pt: [f64; 2], a: Point, b: Point| -> f64 {
            let vx = b.x - a.x;
            let vy = b.y - a.y;
            let len2 = vx * vx + vy * vy;
            if len2 <= 1e-12 {
                return (pt[0] - a.x).hypot(pt[1] - a.y);
            }
            let t = (((pt[0] - a.x) * vx + (pt[1] - a.y) * vy) / len2).clamp(0.0, 1.0);
            (pt[0] - (a.x + t * vx)).hypot(pt[1] - (a.y + t * vy))
        };
        for el in &project.elements {
            if el.story != story {
                continue;
            }
            let Shape::Zone { spec } = &el.shape else {
                continue;
            };
            if spec.outline.len() < 3 {
                continue;
            }
            let pts_attr: Vec<String> = spec
                .outline
                .iter()
                .map(|p| {
                    let (px, py) = project_world_to_px([p.x, p.y]);
                    format!("{px:.1},{py:.1}")
                })
                .collect();
            let max_depth = (2.5 * spec.height).max(7.5);
            let min_x = spec.outline.iter().fold(f64::INFINITY, |a, b| a.min(b.x));
            let min_y = spec.outline.iter().fold(f64::INFINITY, |a, b| a.min(b.y));
            let max_x = spec
                .outline
                .iter()
                .fold(f64::NEG_INFINITY, |a, b| a.max(b.x));
            let max_y = spec
                .outline
                .iter()
                .fold(f64::NEG_INFINITY, |a, b| a.max(b.y));
            let near: Vec<[f64; 2]> = daylight_pts
                .iter()
                .copied()
                .filter(|pt| {
                    let on_edge = (0..spec.outline.len()).any(|i| {
                        pt_seg_dist(
                            *pt,
                            spec.outline[i],
                            spec.outline[(i + 1) % spec.outline.len()],
                        ) <= 0.65
                    });
                    let in_box = pt[0] >= min_x - 0.65
                        && pt[0] <= max_x + 0.65
                        && pt[1] >= min_y - 0.65
                        && pt[1] <= max_y + 0.65;
                    on_edge || in_box
                })
                .collect();
            if near.is_empty() {
                svg.push_str(&format!(
                    "<polygon points=\"{}\" fill=\"#64748b\" fill-opacity=\"0.14\" stroke=\"#475569\" stroke-width=\"1.6\" stroke-dasharray=\"5,4\"/>",
                    pts_attr.join(" ")
                ));
            } else {
                let furthest = spec
                    .outline
                    .iter()
                    .map(|v| {
                        near.iter()
                            .map(|s| (v.x - s[0]).hypot(v.y - s[1]))
                            .fold(f64::INFINITY, f64::min)
                    })
                    .fold(0.0_f64, f64::max);
                if furthest > max_depth + 1e-3 {
                    svg.push_str(&format!(
                        "<polygon points=\"{}\" fill=\"#ea580c\" fill-opacity=\"0.14\" stroke=\"#ea580c\" stroke-width=\"2.0\" stroke-dasharray=\"6,4\"/>",
                        pts_attr.join(" ")
                    ));
                } else {
                    svg.push_str(&format!(
                        "<polygon points=\"{}\" fill=\"#f59e0b\" fill-opacity=\"0.12\" stroke=\"#f59e0b\" stroke-width=\"1.2\"/>",
                        pts_attr.join(" ")
                    ));
                }
            }
            daylight_depth_drawn += 1;
        }
        for s in &daylight_pts {
            let (px, py) = project_world_to_px(*s);
            svg.push_str(&format!(
                "<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"4\" fill=\"#f59e0b\" stroke=\"#78350f\" stroke-width=\"1\"/>"
            ));
        }
    }

    // 0c. structural_skeleton overlay (grid lines, beams, load-bearing walls, columns)
    if is_plan && applied_overlays.contains(&AnnotatedOverlay::StructuralSkeleton) {
        let mut sorted_stories = project.stories.clone();
        sorted_stories.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
        let lower_story = sorted_stories
            .windows(2)
            .find(|w| w[1].id == story)
            .map(|w| w[0].id);
        let max_span_m = project
            .program_graph
            .structural_intent
            .as_ref()
            .and_then(|s| s.max_span_m)
            .unwrap_or(9.0);
        let pt_seg_dist = |pt: [f64; 2], a: Point, b: Point| -> f64 {
            let vx = b.x - a.x;
            let vy = b.y - a.y;
            let len2 = vx * vx + vy * vy;
            if len2 <= 1e-12 {
                return (pt[0] - a.x).hypot(pt[1] - a.y);
            }
            let t = (((pt[0] - a.x) * vx + (pt[1] - a.y) * vy) / len2).clamp(0.0, 1.0);
            (pt[0] - (a.x + t * vx)).hypot(pt[1] - (a.y + t * vy))
        };
        let supported_below = |center: Point| -> bool {
            let Some(lid) = lower_story else {
                return true;
            };
            project.elements.iter().any(|e| {
                if e.story != lid || e.worksheet.is_some() || e.scope.as_deref() == Some("site") {
                    return false;
                }
                match &e.shape {
                    Shape::Column { center: lc, .. } => center.distance(*lc) <= 0.35,
                    Shape::Wall {
                        start,
                        end,
                        thickness,
                        ..
                    } if e.material == crate::model::Material::Concrete
                        || *thickness >= 0.18
                        || e.scope.as_deref() == Some("structure") =>
                    {
                        pt_seg_dist([center.x, center.y], *start, *end) <= 0.35
                    }
                    _ => false,
                }
            })
        };
        for el in &project.elements {
            if el.story != story || el.worksheet.is_some() {
                continue;
            }
            match &el.shape {
                Shape::Drafting { spec } => {
                    if let crate::drafting::DraftingGeometry::GridElement { spec: gspec } =
                        &spec.geometry
                    {
                        let (x0, y0) = project_world_to_px([gspec.start.x, gspec.start.y]);
                        let (x1, y1) = project_world_to_px([gspec.end.x, gspec.end.y]);
                        svg.push_str(&format!(
                            "<line x1=\"{x0:.1}\" y1=\"{y0:.1}\" x2=\"{x1:.1}\" y2=\"{y1:.1}\" stroke=\"#6366f1\" stroke-width=\"1.2\" stroke-dasharray=\"8,4\"/>"
                        ));
                        structural_skeleton_drawn += 1;
                    }
                }
                Shape::Beam { start, end, .. } => {
                    let color = if start.distance(*end) > max_span_m + 1e-3 {
                        "#dc2626"
                    } else {
                        "#4338ca"
                    };
                    let (x0, y0) = project_world_to_px([start.x, start.y]);
                    let (x1, y1) = project_world_to_px([end.x, end.y]);
                    svg.push_str(&format!(
                        "<line x1=\"{x0:.1}\" y1=\"{y0:.1}\" x2=\"{x1:.1}\" y2=\"{y1:.1}\" stroke=\"{color}\" stroke-width=\"2.6\"/>"
                    ));
                    structural_skeleton_drawn += 1;
                }
                Shape::Column { center, .. } => {
                    let (px, py) = project_world_to_px([center.x, center.y]);
                    if supported_below(*center) {
                        svg.push_str(&format!(
                            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"10\" height=\"10\" fill=\"#4338ca\" stroke=\"#ffffff\" stroke-width=\"1\"/>",
                            px - 5.0,
                            py - 5.0
                        ));
                    } else {
                        svg.push_str(&format!(
                            "<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"10\" fill=\"none\" stroke=\"#dc2626\" stroke-width=\"2.4\"/>\
                             <line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#dc2626\" stroke-width=\"2.2\"/>\
                             <line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#dc2626\" stroke-width=\"2.2\"/>",
                            px - 6.0,
                            py - 6.0,
                            px + 6.0,
                            py + 6.0,
                            px - 6.0,
                            py + 6.0,
                            px + 6.0,
                            py - 6.0
                        ));
                    }
                    structural_skeleton_drawn += 1;
                }
                _ => {}
            }
        }
    }

    // 1. human_locks overlay
    if is_plan && applied_overlays.contains(&AnnotatedOverlay::HumanLocks) {
        for lock in &project.design_locks.locks {
            if lock.owner != LockOwner::Human {
                continue;
            }
            match &lock.target {
                LockTarget::Region {
                    story: lock_story,
                    polygon,
                } => {
                    if lock_story.is_some_and(|s| s != story) || polygon.len() < 3 {
                        continue;
                    }
                    let pts: Vec<String> = polygon
                        .iter()
                        .map(|p| {
                            let (px, py) = project_world_to_px(*p);
                            format!("{px:.1},{py:.1}")
                        })
                        .collect();
                    let (lx, ly) = project_world_to_px(polygon[0]);
                    let lock_text = format!("LOCK:{}", lock.lock_id);
                    let bw = (estimate_text_width_px(&lock_text, 11.0) + 16.0)
                        .clamp(64.0, (w_f - 16.0).max(64.0));
                    let bx = (lx + 4.0).clamp(4.0, (w_f - bw - 4.0).max(4.0));
                    let by = (ly - 22.0).max(4.0);
                    svg.push_str(&format!(
                        "<polygon points=\"{}\" fill=\"#c81e1e\" fill-opacity=\"0.16\" stroke=\"#c81e1e\" stroke-width=\"2.5\" stroke-dasharray=\"8,4\"/>",
                        pts.join(" ")
                    ));
                    svg.push_str(&format!(
                        "<rect x=\"{bx:.1}\" y=\"{by:.1}\" width=\"{bw:.1}\" height=\"20\" rx=\"4\" fill=\"#c81e1e\"/><text x=\"{:.1}\" y=\"{:.1}\" font-family=\"Noto Sans SC\" font-size=\"11\" fill=\"#ffffff\">{}</text>",
                        bx + 8.0,
                        by + 14.0,
                        xml_escape(&lock_text)
                    ));
                    lock_overlays_drawn += 1;
                }
                LockTarget::Element {
                    semantic_key,
                    element_id,
                } => {
                    if let Some(el) = project.elements.iter().find(|e| {
                        element_id.is_some_and(|id| e.id == id)
                            || semantic_key
                                .as_deref()
                                .is_some_and(|k| e.semantic_key.as_deref() == Some(k))
                    }) && let Some(b) = element_xy_bbox(project, el, None)
                    {
                        let (x0, y0) = project_world_to_px([b[0], b[3]]);
                        let (x1, y1) = project_world_to_px([b[2], b[1]]);
                        svg.push_str(&format!(
                            "<rect x=\"{x0:.1}\" y=\"{y0:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"#c81e1e\" fill-opacity=\"0.14\" stroke=\"#c81e1e\" stroke-width=\"2\" stroke-dasharray=\"6,3\"/>",
                            (x1 - x0).max(6.0),
                            (y1 - y0).max(6.0)
                        ));
                        lock_overlays_drawn += 1;
                    }
                }
            }
        }
        for el in &project.elements {
            if el.manual_lock
                && el.story == story
                && let Some(b) = element_xy_bbox(project, el, None)
            {
                let (x0, y0) = project_world_to_px([b[0], b[3]]);
                let (x1, y1) = project_world_to_px([b[2], b[1]]);
                svg.push_str(&format!(
                    "<rect x=\"{x0:.1}\" y=\"{y0:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"#9b1c1c\" fill-opacity=\"0.15\" stroke=\"#9b1c1c\" stroke-width=\"2\"/>",
                    (x1 - x0).max(8.0),
                    (y1 - y0).max(8.0)
                ));
                lock_overlays_drawn += 1;
            }
        }
    }

    // 2. flow_arrows overlay (drawn before room labels so cards stay legible)
    if is_plan
        && applied_overlays.contains(&AnnotatedOverlay::FlowArrows)
        && !project.program_graph.relations.is_empty()
    {
        let zone_center = |token: &str| -> Option<[f64; 2]> {
            if token == "site_entry" {
                if let Some(sc) = &project.site_constraints
                    && sc.plot_polygon.len() >= 2
                {
                    let a = sc.plot_polygon[0];
                    let b = sc.plot_polygon[1];
                    return Some([0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])]);
                }
                return Some([0.5 * (world_bounds[0] + world_bounds[2]), world_bounds[1]]);
            }
            for el in &project.elements {
                if el.story != story {
                    continue;
                }
                let Shape::Zone { spec } = &el.shape else {
                    continue;
                };
                if spec.outline.is_empty() {
                    continue;
                }
                let stripped = el
                    .semantic_key
                    .as_deref()
                    .and_then(|s| s.strip_prefix("zone:").or_else(|| s.strip_prefix("zone.")));
                let hit = el.semantic_key.as_deref() == Some(token)
                    || stripped == Some(token)
                    || el.name == token
                    || format!("zone:{}", el.id) == token;
                if hit {
                    let (sx, sy) = spec
                        .outline
                        .iter()
                        .fold((0.0, 0.0), |acc, p| (acc.0 + p.x, acc.1 + p.y));
                    let n = spec.outline.len() as f64;
                    return Some([sx / n, sy / n]);
                }
            }
            None
        };
        for rel in &project.program_graph.relations {
            let (Some(a), Some(b)) = (zone_center(&rel.from), zone_center(&rel.to)) else {
                continue;
            };
            let (ax, ay) = project_world_to_px(a);
            let (bx, by) = project_world_to_px(b);
            let mx = 0.5 * (ax + bx);
            let my = 0.5 * (ay + by);
            match rel.kind {
                RelationKind::Flow => {
                    let dx = bx - ax;
                    let dy = by - ay;
                    let len = dx.hypot(dy).max(1.0);
                    let ux = dx / len;
                    let uy = dy / len;
                    let px_n = -uy;
                    let py_n = ux;
                    let tip_x = ax + dx * 0.68;
                    let tip_y = ay + dy * 0.68;
                    let head = 9.0;
                    let wing = 4.5;
                    svg.push_str(&format!(
                        "<line x1=\"{ax:.1}\" y1=\"{ay:.1}\" x2=\"{bx:.1}\" y2=\"{by:.1}\" stroke=\"#2563eb\" stroke-width=\"2.4\"/>\
                         <polygon points=\"{tip_x:.1},{tip_y:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"#2563eb\"/>",
                        tip_x - ux * head + px_n * wing,
                        tip_y - uy * head + py_n * wing,
                        tip_x - ux * head - px_n * wing,
                        tip_y - uy * head - py_n * wing
                    ));
                    flow_arrows_drawn += 1;
                }
                RelationKind::Adjacent => {
                    svg.push_str(&format!(
                        "<line x1=\"{ax:.1}\" y1=\"{ay:.1}\" x2=\"{bx:.1}\" y2=\"{by:.1}\" stroke=\"#059669\" stroke-width=\"2.2\"/>\
                         <circle cx=\"{mx:.1}\" cy=\"{my:.1}\" r=\"4.5\" fill=\"#059669\"/>"
                    ));
                    flow_arrows_drawn += 1;
                }
                RelationKind::Separated => {
                    svg.push_str(&format!(
                        "<line x1=\"{ax:.1}\" y1=\"{ay:.1}\" x2=\"{bx:.1}\" y2=\"{by:.1}\" stroke=\"#d97706\" stroke-width=\"2.0\" stroke-dasharray=\"6,4\"/>\
                         <line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#d97706\" stroke-width=\"2.2\"/>\
                         <line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#d97706\" stroke-width=\"2.2\"/>",
                        mx - 5.0,
                        my - 5.0,
                        mx + 5.0,
                        my + 5.0,
                        mx - 5.0,
                        my + 5.0,
                        mx + 5.0,
                        my - 5.0
                    ));
                    flow_arrows_drawn += 1;
                }
            }
        }
    }

    // 3. room_labels_and_area overlay (opaque mask covering native 3-line Zone label)
    if is_plan && applied_overlays.contains(&AnnotatedOverlay::RoomLabelsAndArea) {
        let px_per_mm = w_f / 420.0;
        let native_fs = 2.5 * px_per_mm;
        for el in &project.elements {
            if el.story != story {
                continue;
            }
            let Shape::Zone { spec } = &el.shape else {
                continue;
            };
            if spec.outline.is_empty() {
                continue;
            }
            let lp = spec.label_point();
            let (px, py) = project_world_to_px([lp.x, lp.y]);
            let native_top = py - native_fs * 1.15;
            let native_bottom = py + native_fs * 2.85;
            let native_w = estimate_text_width_px(&el.name, native_fs)
                .max(estimate_text_width_px(&format!("Z{:03}", el.id), native_fs))
                .max(estimate_text_width_px(
                    &format!("{:.2} m²", spec.area()),
                    native_fs,
                ))
                + 6.0;
            let label = format!("{} {:.1}m²", el.name, spec.area());
            let text_w = estimate_text_width_px(&label, 12.0);
            let bw = (text_w + 20.0)
                .max(native_w + 14.0)
                .min((w_f - 16.0).max(80.0));
            let bh = (native_bottom - native_top + 10.0).max(36.0);
            let cx = (px + 0.5 * native_w)
                .clamp(4.0 + 0.5 * bw, (w_f - 4.0 - 0.5 * bw).max(4.0 + 0.5 * bw));
            let rx = cx - 0.5 * bw;
            let ry = (native_top - 5.0).clamp(4.0, (h_f - bh - 4.0).max(4.0));
            let ty = ry + 0.5 * bh + 4.2;
            svg.push_str(&format!(
                "<rect x=\"{rx:.1}\" y=\"{ry:.1}\" width=\"{bw:.1}\" height=\"{bh:.1}\" rx=\"5\" fill=\"#ffffff\" fill-opacity=\"1.0\" stroke=\"#1e3a5f\" stroke-width=\"1.3\"/><text x=\"{cx:.1}\" y=\"{ty:.1}\" text-anchor=\"middle\" font-family=\"Noto Sans SC\" font-size=\"12\" fill=\"#0f172a\">{}</text>",
                xml_escape(&label)
            ));
            room_labels_drawn += 1;
        }
    }

    // 4. grid_bubbles overlay
    if is_plan && applied_overlays.contains(&AnnotatedOverlay::GridBubbles) {
        for el in &project.elements {
            if el.story != story {
                continue;
            }
            if let Shape::Drafting { spec } = &el.shape
                && let crate::drafting::DraftingGeometry::GridElement { spec: gspec } =
                    &spec.geometry
                && let Ok(snap) = gspec.snapshot()
            {
                let (px, py) = project_world_to_px([snap.bounds[0].x, snap.bounds[0].y]);
                let bubble_text = snap
                    .text_runs
                    .first()
                    .map(|r| r.text.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| el.name.clone());
                svg.push_str(&format!(
                    "<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"13\" fill=\"#ffffff\" stroke=\"#0f172a\" stroke-width=\"1.8\"/><text x=\"{px:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-family=\"Noto Sans SC\" font-size=\"11\" fill=\"#0f172a\">{}</text>",
                    py + 4.0,
                    xml_escape(&bubble_text)
                ));
                grid_bubbles_drawn += 1;
            }
        }
    }

    // 5. audit_error_markers overlay
    if is_plan && applied_overlays.contains(&AnnotatedOverlay::AuditErrorMarkers) {
        let audit_params = AuditArchitectureParams {
            target: params.target.clone(),
            expected_revision: revision,
            story: Some(story),
            dimensions: None,
            rule_pack: None,
            max_issues: Some(25),
        };
        if let Ok(report) = audit::audit_architecture(project, revision, &audit_params)
            && let Some(issues) = report["issues"].as_array()
        {
            for (idx, issue) in issues.iter().enumerate() {
                if idx >= 12 {
                    break;
                }
                let sev = issue["severity"].as_str().unwrap_or("warning");
                let color = if sev == "error" { "#dc2626" } else { "#d97706" };
                let code = issue["code"].as_str().unwrap_or("ISSUE");
                let mut pos: Option<[f64; 2]> = None;
                if let Some(entities) = issue["entities"].as_array() {
                    for ent in entities.iter().filter_map(Value::as_str) {
                        let key = ent
                            .strip_prefix("element:")
                            .or_else(|| ent.strip_prefix("program:"))
                            .unwrap_or(ent);
                        let id = key.parse::<u64>().ok();
                        if let Some(el) = project.elements.iter().find(|e| {
                            id.is_some_and(|eid| e.id == eid)
                                || e.semantic_key.as_deref() == Some(key)
                        }) && let Some(b) = element_xy_bbox(project, el, None)
                        {
                            pos = Some([0.5 * (b[0] + b[2]), 0.5 * (b[1] + b[3])]);
                            break;
                        }
                    }
                }
                let (px, py) = match pos {
                    Some(pt) => project_world_to_px(pt),
                    None => (
                        40.0 + (idx as f64 % 3.0) * 180.0,
                        32.0 + (idx as f64 / 3.0).floor() * 28.0,
                    ),
                };
                let bw =
                    (estimate_text_width_px(code, 9.5) + 14.0).clamp(60.0, (w_f - 24.0).max(60.0));
                let bx = (px + 14.0).clamp(4.0, (w_f - bw - 4.0).max(4.0));
                let by = (py - 9.0).clamp(4.0, (h_f - 22.0).max(4.0));
                svg.push_str(&format!(
                    "<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"12\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2.6\"/><rect x=\"{bx:.1}\" y=\"{by:.1}\" width=\"{bw:.1}\" height=\"18\" rx=\"3\" fill=\"{color}\" fill-opacity=\"0.92\"/><text x=\"{:.1}\" y=\"{:.1}\" font-family=\"Noto Sans SC\" font-size=\"9.5\" fill=\"#ffffff\">{}</text>",
                    bx + 7.0,
                    by + 12.5,
                    xml_escape(code)
                ));
                error_markers_drawn += 1;
            }
        }
    }

    // 6. north_arrow_scale overlay (screen-space HUD inside A3 inner frame safe zone)
    if applied_overlays.contains(&AnnotatedOverlay::NorthArrowScale) {
        let frame_left = w_f * (10.0 / 420.0);
        let frame_right = w_f * (410.0 / 420.0);
        let frame_top = h_f * (10.0 / 297.0);
        let frame_bottom = h_f * (287.0 / 297.0);
        let nx = (frame_right - 30.0).max(28.0);
        let ny = (frame_top + 30.0).max(28.0);
        svg.push_str(&format!(
            "<circle cx=\"{nx:.1}\" cy=\"{ny:.1}\" r=\"22\" fill=\"#ffffff\" fill-opacity=\"0.92\" stroke=\"#0f172a\" stroke-width=\"1.5\"/><polygon points=\"{nx:.1},{:.1} {:.1},{:.1} {nx:.1},{:.1}\" fill=\"#0f172a\"/><text x=\"{nx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-family=\"Noto Sans SC\" font-size=\"11\" font-weight=\"bold\" fill=\"#0f172a\">N</text>",
            ny - 15.0,
            nx - 7.0,
            ny + 4.0,
            ny - 1.0,
            ny + 16.0
        ));
        let span_x = (world_bounds[2] - world_bounds[0]).max(1.0);
        let bar_m = if span_x >= 40.0 {
            10.0
        } else if span_x >= 16.0 {
            5.0
        } else {
            2.0
        };
        let (x0, _) = project_world_to_px([world_bounds[0], world_bounds[1]]);
        let (x1, _) = project_world_to_px([world_bounds[0] + bar_m, world_bounds[1]]);
        let bar_px = (x1 - x0).abs().clamp(40.0, w_f * 0.35);
        let sx = frame_left + 18.0;
        let sy = (frame_bottom - 18.0).max(24.0);
        let sx_end = sx + bar_px;
        let sy_top = sy - 5.0;
        let sy_bot = sy + 5.0;
        svg.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"28\" rx=\"4\" fill=\"#ffffff\" fill-opacity=\"0.92\" stroke=\"#cbd5e1\" stroke-width=\"0.8\"/><line x1=\"{sx:.1}\" y1=\"{sy:.1}\" x2=\"{sx_end:.1}\" y2=\"{sy:.1}\" stroke=\"#0f172a\" stroke-width=\"3\"/><line x1=\"{sx:.1}\" y1=\"{sy_top:.1}\" x2=\"{sx:.1}\" y2=\"{sy_bot:.1}\" stroke=\"#0f172a\" stroke-width=\"2\"/><line x1=\"{sx_end:.1}\" y1=\"{sy_top:.1}\" x2=\"{sx_end:.1}\" y2=\"{sy_bot:.1}\" stroke=\"#0f172a\" stroke-width=\"2\"/><text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-family=\"Noto Sans SC\" font-size=\"11\" fill=\"#0f172a\">{bar_m:.0} m</text>",
            sx - 8.0,
            sy - 18.0,
            bar_px + 16.0,
            sx + bar_px * 0.5,
            sy - 6.0
        ));
    }

    svg.push_str("</svg>");
    let mut options = svg2pdf::usvg::Options {
        font_family: "Noto Sans SC".into(),
        ..Default::default()
    };
    options
        .fontdb_mut()
        .load_font_data(crate::bundled_font::BUNDLED_CJK_FONT.to_vec());
    let tree = svg2pdf::usvg::Tree::from_str(&svg, &options).map_err(|e| {
        SteeringError::new(
            "ANNOTATION_SVG_FAILED",
            e.to_string(),
            "Retry with fewer overlays",
        )
    })?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).ok_or_else(|| {
        SteeringError::new(
            "ANNOTATION_RENDER_FAILED",
            "Cannot allocate overlay pixmap",
            "Reduce resolution",
        )
    })?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let layer = pixmap.data();
    for i in 0..(width as usize * height as usize) {
        let a = layer[i * 4 + 3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        for c in 0..3 {
            let src = layer[i * 4 + c] as f32;
            let dst = rgba[i * 4 + c] as f32;
            rgba[i * 4 + c] = (src + dst * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
        }
        rgba[i * 4 + 3] = 255;
    }

    let image = image::RgbaImage::from_raw(width, height, rgba).ok_or_else(|| {
        SteeringError::new(
            "ANNOTATION_RENDER_FAILED",
            "Cannot encode annotated RGBA buffer",
            "Retry with default resolution",
        )
    })?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| SteeringError::new("ANNOTATION_ENCODE_FAILED", e.to_string(), "Retry"))?;
    let sha256 = format!("{:x}", Sha256::digest(&png));

    let mut written_path: Option<String> = None;
    if let Some(raw_path) = params.output_path.as_deref() {
        let dest = view_snapshot::checked_png_output_path(raw_path).map_err(|e| {
            SteeringError::new(
                e.code,
                e.message,
                "Pass an absolute .png path in an existing directory",
            )
        })?;
        view_snapshot::write_png_atomically(&dest, &png).map_err(|e| {
            SteeringError::new(e.code, e.message, "Ensure output directory is writable")
        })?;
        written_path = Some(dest.to_string_lossy().into_owned());
    }

    let image_base64 = if params.include_base64 && png.len() <= MAX_INLINE_BASE64_BYTES {
        Some(encode_base64(&png))
    } else {
        None
    };

    let mut result = json!({
        "status": "rendered",
        "path": written_path,
        "width": width,
        "height": height,
        "bytes": png.len(),
        "sha256": sha256,
        "view_type": params.view_type,
        "story": story,
        "crop_m": world_bounds,
        "overlays_applied": applied_overlays.into_iter().collect::<Vec<_>>(),
        "skipped_2d_overlays": skipped_2d_overlays,
        "annotations_summary": {
            "room_labels": room_labels_drawn,
            "grid_bubbles": grid_bubbles_drawn,
            "audit_error_markers": error_markers_drawn,
            "human_locks": lock_overlays_drawn,
            "flow_arrows": flow_arrows_drawn,
            "site_envelope": site_envelope_drawn,
            "daylight_depth": daylight_depth_drawn,
            "structural_skeleton": structural_skeleton_drawn,
        },
        "warnings": warnings,
    });
    if params.view_type == AnnotatedViewType::Elevation {
        result["elevation_side"] = json!(elevation_side);
    }
    if let Some(b64) = image_base64 {
        result["image_base64"] = json!(b64);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_badge_widths_fit_long_lock_and_error_codes() {
        let lock_w = estimate_text_width_px("LOCK:lock.human_courtyard", 11.0) + 16.0;
        assert!(lock_w > 170.0, "expected >170px, got {lock_w}");
        let err_w = estimate_text_width_px("CIRCULATION_UNREACHABLE_ZONE", 9.5) + 14.0;
        assert!(err_w > 180.0, "expected >180px, got {err_w}");
    }

    #[test]
    fn overlay_plan_2d_classification() {
        assert!(!AnnotatedOverlay::NorthArrowScale.is_plan_2d_overlay());
        for ov in [
            AnnotatedOverlay::RoomLabelsAndArea,
            AnnotatedOverlay::GridBubbles,
            AnnotatedOverlay::AuditErrorMarkers,
            AnnotatedOverlay::HumanLocks,
            AnnotatedOverlay::FlowArrows,
            AnnotatedOverlay::SiteEnvelope,
            AnnotatedOverlay::DaylightDepth,
            AnnotatedOverlay::StructuralSkeleton,
        ] {
            assert!(ov.is_plan_2d_overlay(), "{ov:?} should be plan 2D overlay");
        }
    }
}

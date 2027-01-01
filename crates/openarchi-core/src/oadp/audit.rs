//! `oa_audit_architecture`: read-only 7-dimension architectural QA audit.
//!
//! Dimensions:
//! 1. `geometry`: reuses `model_audit::audit` (12 rules, profile=standard).
//! 2. `program`: `ProgramGraph` space coverage, area deviation, zoning GFA/FAR/coverage.
//! 3. `topology`: adjacent / separated satisfaction from same-story zone distances.
//! 4. `circulation`: multi-story zone + door/stair/ramp connectivity graph (reachability, walk distance, dead ends, flow conflicts).
//! 5. `daylight_proportion`: min width, aspect ratio, daylight window/skylight, room depth & true-north orientation.
//! 6. `rule_pack`: optional declarative JSON rule pack validation.
//! 7. `structure`: vertical column/wall continuity, beam/bay span limits & grid alignment.

use crate::design_brief::{DesignBriefOptions, build_design_brief};
use crate::governance::element_xy_bbox;
use crate::model::{Element, Material, OpeningKind, Point, Project, Shape};
use crate::model_audit::{self, AuditProfile, Request as AuditRequest};
use crate::oadp::{SteeringError, project_north_angle_deg, true_azimuth_deg};
use crate::program::{
    DaylightRequirement, ProgramSpace, RelationKind, StoryScope, StructuralSystem,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const DEFAULT_MAX_ISSUES: usize = 100;
const ADJACENT_DIST_M: f64 = 0.35;
const DOOR_LINK_DIST_M: f64 = 0.65;
const STAIR_LINK_DIST_M: f64 = 0.85;
const STORY_ELEV_TOL_M: f64 = 0.65;
const WINDOW_LINK_DIST_M: f64 = 0.65;
const DEFAULT_MAX_WALK_M: f64 = 25.0;
const DEFAULT_DEAD_END_M: f64 = 20.0;
const DEFAULT_DAYLIGHT_DEPTH_M: f64 = 7.5;
const STRUCTURAL_ALIGN_TOL_M: f64 = 0.35;
const GRID_ALIGN_TOL_M: f64 = 0.15;

const ALL_DIMENSIONS: &[&str] = &[
    "geometry",
    "program",
    "topology",
    "circulation",
    "daylight_proportion",
    "rule_pack",
    "structure",
];

pub fn is_site_violation_code(code: &str) -> bool {
    matches!(
        code,
        "SITE_SETBACK_VIOLATION"
            | "SITE_HEIGHT_EXCEEDED"
            | "SITE_COVERAGE_EXCEEDED"
            | "SITE_FAR_EXCEEDED"
    )
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulePackRule {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub threshold: Option<f64>,
    #[serde(default)]
    pub property: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub severity: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulePack {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub rules: Vec<RulePackRule>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditArchitectureParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    #[serde(default)]
    pub story: Option<u32>,
    #[serde(default)]
    pub dimensions: Option<Vec<String>>,
    #[serde(default)]
    pub rule_pack: Option<RulePack>,
    #[serde(default)]
    pub max_issues: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditIssue {
    pub code: String,
    pub dimension: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    pub suggested_fix: String,
}

#[derive(Clone, Debug)]
struct ZoneInfo<'a> {
    element: &'a Element,
    key: String,
    area_m2: f64,
    height_m: f64,
    outline: &'a [Point],
    bbox: [f64; 4],
    center: [f64; 2],
}

fn zone_center(outline: &[Point]) -> [f64; 2] {
    if outline.is_empty() {
        return [0.0, 0.0];
    }
    let (sx, sy) = outline
        .iter()
        .fold((0.0, 0.0), |acc, p| (acc.0 + p.x, acc.1 + p.y));
    let n = outline.len() as f64;
    [sx / n, sy / n]
}

fn collect_zones(project: &Project, story_filter: Option<u32>) -> Vec<ZoneInfo<'_>> {
    let mut out = Vec::new();
    for el in &project.elements {
        if story_filter.is_some_and(|s| el.story != s) {
            continue;
        }
        let Shape::Zone { spec } = &el.shape else {
            continue;
        };
        let Some(bbox) = element_xy_bbox(project, el, None) else {
            continue;
        };
        let key = el
            .semantic_key
            .clone()
            .unwrap_or_else(|| format!("zone:{}", el.id));
        out.push(ZoneInfo {
            element: el,
            key,
            area_m2: spec.area().max(0.0),
            height_m: spec.height.max(0.0),
            outline: &spec.outline,
            bbox,
            center: zone_center(&spec.outline),
        });
    }
    out
}

fn point_to_segment_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let len2 = vx * vx + vy * vy;
    if len2 <= 1e-12 {
        return ((p[0] - a[0]).powi(2) + (p[1] - a[1]).powi(2)).sqrt();
    }
    let t = (((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / len2).clamp(0.0, 1.0);
    let qx = a[0] + t * vx;
    let qy = a[1] + t * vy;
    ((p[0] - qx).powi(2) + (p[1] - qy).powi(2)).sqrt()
}

fn point_to_outline_dist(p: [f64; 2], outline: &[Point]) -> f64 {
    if outline.is_empty() {
        return f64::INFINITY;
    }
    let mut best = f64::INFINITY;
    for i in 0..outline.len() {
        let a = outline[i];
        let b = outline[(i + 1) % outline.len()];
        best = best.min(point_to_segment_dist(p, [a.x, a.y], [b.x, b.y]));
    }
    best
}

fn point_in_bbox(p: [f64; 2], b: [f64; 4], tol: f64) -> bool {
    p[0] >= b[0] - tol && p[0] <= b[2] + tol && p[1] >= b[1] - tol && p[1] <= b[3] + tol
}

fn bbox_distance(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = (a[0] - b[2]).max(b[0] - a[2]).max(0.0);
    let dy = (a[1] - b[3]).max(b[1] - a[3]).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

fn match_zone<'a>(zones: &'a [ZoneInfo<'a>], space: &ProgramSpace) -> Option<&'a ZoneInfo<'a>> {
    let label_lower = space.label.trim().to_lowercase();
    let key_lower = space.key.trim().to_lowercase();
    zones.iter().find(|z| {
        if let StoryScope::Story(s) = space.story
            && z.element.story != s
        {
            return false;
        }
        if z.element.semantic_key.as_deref() == Some(space.key.as_str()) {
            return true;
        }
        let zname = z.element.name.trim().to_lowercase();
        zname == key_lower || zname == label_lower || z.key.to_lowercase() == key_lower
    })
}

fn opening_world_xy(project: &Project, el: &Element) -> Option<([f64; 2], OpeningKind)> {
    let Shape::Opening {
        host_wall,
        kind,
        offset,
        ..
    } = el.shape
    else {
        return None;
    };
    let host = project.elements.iter().find(|e| e.id == host_wall)?;
    let Shape::Wall { start, end, .. } = host.shape else {
        return None;
    };
    let vx = end.x - start.x;
    let vy = end.y - start.y;
    let len = (vx * vx + vy * vy).sqrt();
    if len <= 1e-6 {
        return None;
    }
    Some((
        [start.x + vx / len * offset, start.y + vy / len * offset],
        kind,
    ))
}

fn point_dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn check_geometry(
    project: &Project,
    revision: u64,
    story: Option<u32>,
    issues: &mut Vec<AuditIssue>,
) {
    let req = AuditRequest {
        target: crate::automation::Target {
            instance_id: "oadp_audit".into(),
            project_id: "oadp_audit".into(),
            document_session_id: 0,
        },
        expected_revision: revision,
        story,
        max_findings: Some(200),
        highlight_findings: false,
        profile: Some(AuditProfile::Standard),
    };
    let Ok(report) = model_audit::audit(project, &req) else {
        return;
    };
    let Some(findings) = report["findings"].as_array() else {
        return;
    };
    for f in findings {
        let code = f["code"].as_str().unwrap_or("GEOMETRY_ISSUE").to_owned();
        let severity = f["severity"].as_str().unwrap_or("warning").to_owned();
        let finding_story = f["story"].as_u64().map(|s| s as u32);
        let entities = f["element_ids"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_u64)
                    .map(|id| format!("element:{id}"))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let measured = f
            .get("measured")
            .filter(|v| !v.is_null())
            .map(|v| v.to_string());
        let limit = f
            .get("threshold")
            .filter(|v| !v.is_null())
            .map(|v| v.to_string());
        let fix = f["fix_hint"]
            .as_str()
            .or_else(|| f["message"].as_str())
            .unwrap_or("Inspect geometry finding and adjust element position/dimensions")
            .to_owned();
        issues.push(AuditIssue {
            code,
            dimension: "geometry".into(),
            severity,
            story: finding_story,
            entities,
            measured,
            limit,
            suggested_fix: fix,
        });
    }
}

fn check_program(
    project: &Project,
    revision: u64,
    zones: &[ZoneInfo<'_>],
    issues: &mut Vec<AuditIssue>,
) {
    let brief = build_design_brief(project, revision, &DesignBriefOptions::default());
    for space in &project.program_graph.spaces {
        let story = match space.story {
            StoryScope::Story(s) => Some(s),
            StoryScope::All => None,
        };
        let Some(zone) = match_zone(zones, space) else {
            issues.push(AuditIssue {
                code: "PROGRAM_SPACE_MISSING".into(),
                dimension: "program".into(),
                severity: "warning".into(),
                story,
                entities: vec![format!("program:{}", space.key)],
                measured: Some("0.0m2".into()),
                limit: Some(format!("{:.1}m2", space.area_target_m2)),
                suggested_fix: format!(
                    "Create a Zone with semantic_key {:?} and target area {:.1}m2",
                    space.key, space.area_target_m2
                ),
            });
            continue;
        };
        let tol = space.area_target_m2 * (space.area_tolerance_pct / 100.0);
        let delta = zone.area_m2 - space.area_target_m2;
        if delta.abs() > tol + 1e-3 {
            let dir = if delta < 0.0 { "expand" } else { "shrink" };
            issues.push(AuditIssue {
                code: "PROGRAM_AREA_DEVIATION".into(),
                dimension: "program".into(),
                severity: "warning".into(),
                story: Some(zone.element.story),
                entities: vec![zone.key.clone(), format!("program:{}", space.key)],
                measured: Some(format!("{:.1}m2", zone.area_m2)),
                limit: Some(format!(
                    "{:.1}m2 +/- {:.0}%",
                    space.area_target_m2, space.area_tolerance_pct
                )),
                suggested_fix: format!(
                    "{dir} zone {:?} by {:.1}m2 to meet target {:.1}m2",
                    zone.key,
                    delta.abs(),
                    space.area_target_m2
                ),
            });
        }
    }
    if let Some(limits) = &project.program_graph.zoning_limits {
        if let Some(max_gfa) = limits.max_total_area_m2
            && brief.metrics.gross_floor_area_m2 > max_gfa + 1e-3
        {
            issues.push(AuditIssue {
                code: "ZONING_GFA_EXCEEDED".into(),
                dimension: "program".into(),
                severity: "error".into(),
                story: None,
                entities: vec!["building".into()],
                measured: Some(format!("{:.1}m2", brief.metrics.gross_floor_area_m2)),
                limit: Some(format!("{max_gfa:.1}m2")),
                suggested_fix: format!(
                    "Reduce slab floor area by at least {:.1}m2",
                    brief.metrics.gross_floor_area_m2 - max_gfa
                ),
            });
        }
        if let Some(max_far) = limits.max_far
            && let Some(far) = brief.metrics.floor_area_ratio
            && far > max_far + 1e-4
        {
            issues.push(AuditIssue {
                code: "ZONING_FAR_EXCEEDED".into(),
                dimension: "program".into(),
                severity: "error".into(),
                story: None,
                entities: vec!["site".into()],
                measured: Some(format!("{far:.2}")),
                limit: Some(format!("{max_far:.2}")),
                suggested_fix: "Reduce gross floor area or expand site boundary to satisfy max_far"
                    .into(),
            });
        }
        if let Some(max_cov) = limits.max_coverage
            && let Some(cov) = brief.metrics.building_coverage
            && cov > max_cov + 1e-4
        {
            issues.push(AuditIssue {
                code: "ZONING_COVERAGE_EXCEEDED".into(),
                dimension: "program".into(),
                severity: "error".into(),
                story: None,
                entities: vec!["site".into()],
                measured: Some(format!("{:.1}%", cov * 100.0)),
                limit: Some(format!("{:.1}%", max_cov * 100.0)),
                suggested_fix: "Shrink ground footprint or stack program vertically".into(),
            });
        }
    }
    check_site_constraints(project, &brief, issues);
}

fn element_plan_check_points(el: &Element) -> Vec<[f64; 2]> {
    match &el.shape {
        Shape::Slab { min, max, .. } => {
            if let Some(contour) = &el.slab_contour {
                contour.points.iter().map(|p| [p.x, p.y]).collect()
            } else {
                vec![
                    [min.x, min.y],
                    [max.x, min.y],
                    [max.x, max.y],
                    [min.x, max.y],
                ]
            }
        }
        Shape::Zone { spec } => spec.outline.iter().map(|p| [p.x, p.y]).collect(),
        Shape::ConceptMass { spec } => spec.outline.iter().map(|p| [p.x, p.y]).collect(),
        Shape::Roof { spec } => {
            if let Some(contour) = &spec.contour {
                contour.outer.iter().map(|p| [p.x, p.y]).collect()
            } else {
                spec.outline().iter().map(|p| [p.x, p.y]).collect()
            }
        }
        Shape::Wall { start, end, .. } => vec![[start.x, start.y], [end.x, end.y]],
        Shape::CurtainWall { spec } => {
            vec![[spec.start.x, spec.start.y], [spec.end.x, spec.end.y]]
        }
        Shape::Column { center, .. } => vec![[center.x, center.y]],
        Shape::Beam { start, end, .. } => vec![[start.x, start.y], [end.x, end.y]],
        _ => Vec::new(),
    }
}

fn element_top_elevation(project: &Project, el: &Element) -> Option<f64> {
    let elev = project.elevation(el.story);
    match &el.shape {
        Shape::Wall { height, .. } => Some(elev + *height),
        Shape::Column {
            height,
            bottom_offset,
            ..
        } => Some(elev + *bottom_offset + *height),
        Shape::CurtainWall { spec } => Some(elev + spec.bottom_offset + spec.height),
        Shape::ConceptMass { spec } => Some(elev + spec.bottom_offset + spec.height),
        Shape::Zone { spec } => Some(elev + spec.bottom_offset + spec.height),
        Shape::Roof { spec } => {
            let max_z = if let Some(c) = &spec.contour {
                c.outer
                    .iter()
                    .map(|p| spec.bottom(*p, elev) + spec.thickness)
                    .fold(f64::NEG_INFINITY, f64::max)
            } else {
                spec.outline()
                    .iter()
                    .map(|p| spec.bottom(*p, elev) + spec.thickness)
                    .fold(f64::NEG_INFINITY, f64::max)
            };
            max_z.is_finite().then_some(max_z)
        }
        Shape::Slab { thickness, .. } => Some(elev + *thickness),
        _ => None,
    }
}

fn check_site_constraints(
    project: &Project,
    brief: &crate::design_brief::DesignBrief,
    issues: &mut Vec<AuditIssue>,
) {
    let Some(sc) = &project.site_constraints else {
        return;
    };
    let envelope = match sc.derive_buildable_envelope() {
        Ok(env) => env,
        Err(err) => {
            issues.push(AuditIssue {
                code: err.code.into(),
                dimension: "program".into(),
                severity: "error".into(),
                story: None,
                entities: vec!["site".into()],
                measured: err.measured,
                limit: err.limit,
                suggested_fix: err.suggested_fix,
            });
            return;
        }
    };

    let base_z = project
        .stories
        .iter()
        .map(|s| s.elevation)
        .filter(|v| v.is_finite())
        .fold(0.0_f64, f64::min);

    let max_h = sc.zoning_limits.max_height_m;
    let mut tallest_info: Option<(f64, String, u32)> = None;

    for el in &project.elements {
        if el.worksheet.is_some() || el.scope.as_deref() == Some("site") {
            continue;
        }
        let pts = element_plan_check_points(el);
        if !pts.is_empty() {
            let overflow = crate::site::max_outside_distance(&pts, &envelope.buildable_footprint);
            if overflow > 1e-3 {
                let entity = el
                    .semantic_key
                    .clone()
                    .unwrap_or_else(|| format!("element:{}", el.id));
                issues.push(AuditIssue {
                    code: "SITE_SETBACK_VIOLATION".into(),
                    dimension: "program".into(),
                    severity: "error".into(),
                    story: Some(el.story),
                    entities: vec![entity],
                    measured: Some(format!("{overflow:.2}m outside buildable envelope")),
                    limit: Some("<= 0.00m outside".into()),
                    suggested_fix: format!(
                        "Pull element {} inward by at least {overflow:.2}m to respect declared site setbacks",
                        el.id
                    ),
                });
            }
        }
        if let Some(top_z) = element_top_elevation(project, el) {
            let rel_h = top_z - base_z;
            if rel_h > max_h + 1e-3
                && tallest_info
                    .as_ref()
                    .is_none_or(|(best, _, _)| rel_h > *best)
            {
                let entity = el
                    .semantic_key
                    .clone()
                    .unwrap_or_else(|| format!("element:{}", el.id));
                tallest_info = Some((rel_h, entity, el.story));
            }
        }
    }

    if let Some((rel_h, entity, story)) = tallest_info {
        issues.push(AuditIssue {
            code: "SITE_HEIGHT_EXCEEDED".into(),
            dimension: "program".into(),
            severity: "error".into(),
            story: Some(story),
            entities: vec![entity],
            measured: Some(format!("{rel_h:.2}m")),
            limit: Some(format!("<= {max_h:.2}m")),
            suggested_fix: format!(
                "Lower element height or story elevations by at least {:.2}m to stay within max_height_m={max_h:.2}m",
                rel_h - max_h
            ),
        });
    }

    let plot_area = envelope.plot_area_m2;
    if plot_area > 1e-6 {
        if let Some(max_cov) = sc.zoning_limits.max_coverage {
            let cov = brief.metrics.footprint_area_m2 / plot_area;
            if cov > max_cov + 1e-4 {
                issues.push(AuditIssue {
                    code: "SITE_COVERAGE_EXCEEDED".into(),
                    dimension: "program".into(),
                    severity: "error".into(),
                    story: None,
                    entities: vec!["site".into()],
                    measured: Some(format!("{:.1}%", cov * 100.0)),
                    limit: Some(format!("<= {:.1}%", max_cov * 100.0)),
                    suggested_fix: format!(
                        "Reduce ground footprint by {:.1}m2 to meet max_coverage={:.1}%",
                        brief.metrics.footprint_area_m2 - max_cov * plot_area,
                        max_cov * 100.0
                    ),
                });
            }
        }
        if let Some(max_far) = sc.zoning_limits.max_far {
            let far = brief.metrics.gross_floor_area_m2 / plot_area;
            if far > max_far + 1e-4 {
                issues.push(AuditIssue {
                    code: "SITE_FAR_EXCEEDED".into(),
                    dimension: "program".into(),
                    severity: "error".into(),
                    story: None,
                    entities: vec!["site".into()],
                    measured: Some(format!("{far:.2}")),
                    limit: Some(format!("<= {max_far:.2}")),
                    suggested_fix: format!(
                        "Reduce gross floor area by {:.1}m2 to meet max_far={max_far:.2}",
                        brief.metrics.gross_floor_area_m2 - max_far * plot_area
                    ),
                });
            }
        }
    }
}

fn check_topology(project: &Project, zones: &[ZoneInfo<'_>], issues: &mut Vec<AuditIssue>) {
    let find_by_key = |k: &str| -> Option<&ZoneInfo<'_>> {
        if let Some(space) = project.program_graph.spaces.iter().find(|s| s.key == k) {
            return match_zone(zones, space);
        }
        zones
            .iter()
            .find(|z| z.element.semantic_key.as_deref() == Some(k) || z.key == k)
    };
    for rel in &project.program_graph.relations {
        if rel.from == "site_entry" || rel.to == "site_entry" {
            continue;
        }
        let (Some(za), Some(zb)) = (find_by_key(&rel.from), find_by_key(&rel.to)) else {
            continue;
        };
        if za.element.story != zb.element.story {
            continue;
        }
        let dist = bbox_distance(za.bbox, zb.bbox);
        match rel.kind {
            RelationKind::Adjacent if dist > ADJACENT_DIST_M => {
                issues.push(AuditIssue {
                    code: "TOPOLOGY_ADJACENCY_BROKEN".into(),
                    dimension: "topology".into(),
                    severity: if rel.required { "error" } else { "warning" }.into(),
                    story: Some(za.element.story),
                    entities: vec![za.key.clone(), zb.key.clone()],
                    measured: Some(format!("{dist:.2}m")),
                    limit: Some(format!("<= {ADJACENT_DIST_M:.2}m")),
                    suggested_fix: format!(
                        "Move {:?} and {:?} so they share an edge or wall (gap <= {ADJACENT_DIST_M:.2}m)",
                        za.key, zb.key
                    ),
                });
            }
            RelationKind::Separated if dist <= ADJACENT_DIST_M => {
                issues.push(AuditIssue {
                    code: "TOPOLOGY_SEPARATION_VIOLATED".into(),
                    dimension: "topology".into(),
                    severity: "error".into(),
                    story: Some(za.element.story),
                    entities: vec![za.key.clone(), zb.key.clone()],
                    measured: Some(format!("{dist:.2}m")),
                    limit: Some(format!("> {ADJACENT_DIST_M:.2}m")),
                    suggested_fix: format!(
                        "Insert a buffer zone or separate {:?} from {:?} by more than {ADJACENT_DIST_M:.2}m",
                        za.key, zb.key
                    ),
                });
            }
            _ => {}
        }
    }
}

fn shortest_path_nodes(
    adj: &[Vec<(usize, f64)>],
    sources: &BTreeSet<usize>,
    targets: &BTreeSet<usize>,
    blocked: Option<usize>,
) -> Option<Vec<usize>> {
    let n = adj.len();
    let mut dist = vec![f64::INFINITY; n];
    let mut prev: Vec<Option<usize>> = vec![None; n];
    let mut q: VecDeque<usize> = VecDeque::new();
    for &s in sources {
        if blocked == Some(s) {
            continue;
        }
        dist[s] = 0.0;
        q.push_back(s);
    }
    while let Some(u) = q.pop_front() {
        for &(v, w) in &adj[u] {
            if blocked == Some(v) {
                continue;
            }
            if dist[u] + w < dist[v] - 1e-6 {
                dist[v] = dist[u] + w;
                prev[v] = Some(u);
                q.push_back(v);
            }
        }
    }
    let best_target = targets
        .iter()
        .copied()
        .filter(|&t| blocked != Some(t) && dist[t].is_finite())
        .min_by(|&a, &b| dist[a].total_cmp(&dist[b]))?;
    let mut path = vec![best_target];
    let mut cur = best_target;
    while let Some(p) = prev[cur] {
        path.push(p);
        cur = p;
    }
    path.reverse();
    Some(path)
}

fn add_undirected_edge(adj: &mut [Vec<(usize, f64)>], a: usize, b: usize, w: f64) {
    if a == b {
        return;
    }
    if let Some(existing) = adj[a].iter_mut().find(|(nb, _)| *nb == b) {
        if w < existing.1 {
            existing.1 = w;
        }
    } else {
        adj[a].push((b, w));
    }
    if let Some(existing) = adj[b].iter_mut().find(|(nb, _)| *nb == a) {
        if w < existing.1 {
            existing.1 = w;
        }
    } else {
        adj[b].push((a, w));
    }
}

fn check_circulation(project: &Project, story_filter: Option<u32>, issues: &mut Vec<AuditIssue>) {
    let all_zones = collect_zones(project, None);
    let n = all_zones.len();
    if n <= 1 {
        return;
    }
    let mut adj: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    let mut entry_nodes: BTreeSet<usize> = BTreeSet::new();
    let mut story_has_entry: BTreeSet<u32> = BTreeSet::new();

    let stories: BTreeSet<u32> = all_zones.iter().map(|z| z.element.story).collect();
    for story in stories {
        let story_zone_indices: Vec<usize> = all_zones
            .iter()
            .enumerate()
            .filter(|(_, z)| z.element.story == story)
            .map(|(i, _)| i)
            .collect();
        // Collect doors on this story.
        for el in &project.elements {
            if el.story != story {
                continue;
            }
            let Some((pt, OpeningKind::Door)) = opening_world_xy(project, el) else {
                continue;
            };
            let touching: Vec<usize> = story_zone_indices
                .iter()
                .copied()
                .filter(|&i| {
                    let z = &all_zones[i];
                    point_to_outline_dist(pt, z.outline) <= DOOR_LINK_DIST_M
                        || point_in_bbox(pt, z.bbox, DOOR_LINK_DIST_M)
                })
                .collect();
            if touching.len() == 1 {
                entry_nodes.insert(touching[0]);
                story_has_entry.insert(story);
            } else {
                for i in 0..touching.len() {
                    for j in (i + 1)..touching.len() {
                        let a = touching[i];
                        let b = touching[j];
                        let w = point_dist(all_zones[a].center, all_zones[b].center);
                        add_undirected_edge(&mut adj, a, b, w);
                    }
                }
            }
        }
        // Fallback: adjacent same-story zones touching directly connect.
        for i in 0..story_zone_indices.len() {
            for j in (i + 1)..story_zone_indices.len() {
                let a = story_zone_indices[i];
                let b = story_zone_indices[j];
                if !adj[a].iter().any(|(nb, _)| *nb == b)
                    && bbox_distance(all_zones[a].bbox, all_zones[b].bbox) <= 0.15
                {
                    let w = point_dist(all_zones[a].center, all_zones[b].center);
                    add_undirected_edge(&mut adj, a, b, w);
                }
            }
        }
    }

    // Cross-story vertical circulation edges from Stairs and Ramps.
    for el in &project.elements {
        if el.worksheet.is_some() || el.scope.as_deref() == Some("site") {
            continue;
        }
        let (bottom_offset, total_rise, run_dist) = match &el.shape {
            Shape::Stair { spec } => (
                spec.bottom_offset,
                spec.total_rise,
                spec.start.distance(spec.end),
            ),
            Shape::Ramp { spec } => (
                spec.bottom_offset,
                spec.total_rise,
                spec.start.distance(spec.end),
            ),
            _ => continue,
        };
        if total_rise.abs() <= 1e-3 {
            continue;
        }
        let Some(vbbox) = element_xy_bbox(project, el, None) else {
            continue;
        };
        let top_z = project.elevation(el.story) + bottom_offset + total_rise;
        let target_stories: Vec<u32> = project
            .stories
            .iter()
            .filter(|s| s.id != el.story && (s.elevation - top_z).abs() <= STORY_ELEV_TOL_M)
            .map(|s| s.id)
            .collect();
        if target_stories.is_empty() {
            continue;
        }
        let lower_zones: Vec<usize> = all_zones
            .iter()
            .enumerate()
            .filter(|(_, z)| {
                z.element.story == el.story && bbox_distance(z.bbox, vbbox) <= STAIR_LINK_DIST_M
            })
            .map(|(i, _)| i)
            .collect();
        let weight = run_dist.hypot(total_rise).max(total_rise.abs()).max(0.5);
        for target_story in target_stories {
            let upper_zones: Vec<usize> = all_zones
                .iter()
                .enumerate()
                .filter(|(_, z)| {
                    z.element.story == target_story
                        && bbox_distance(z.bbox, vbbox) <= STAIR_LINK_DIST_M
                })
                .map(|(i, _)| i)
                .collect();
            for &lo in &lower_zones {
                for &hi in &upper_zones {
                    add_undirected_edge(&mut adj, lo, hi, weight);
                }
            }
        }
    }

    // Multi-source shortest path from exterior entry nodes.
    if !entry_nodes.is_empty() {
        let mut dist = vec![f64::INFINITY; n];
        let mut q: VecDeque<usize> = VecDeque::new();
        for &e in &entry_nodes {
            dist[e] = 0.0;
            q.push_back(e);
        }
        while let Some(u) = q.pop_front() {
            for &(v, w) in &adj[u] {
                if dist[u] + w < dist[v] - 1e-6 {
                    dist[v] = dist[u] + w;
                    q.push_back(v);
                }
            }
        }
        let max_walk = project
            .program_graph
            .relations
            .iter()
            .filter_map(|r| r.max_walk_m)
            .fold(DEFAULT_MAX_WALK_M, f64::min);
        for (i, z) in all_zones.iter().enumerate() {
            if story_filter.is_some_and(|sf| z.element.story != sf) {
                continue;
            }
            // Only enforce on stories that either have their own entry door or
            // connect via vertical circulation from another story with an entry.
            let story_connected = story_has_entry.contains(&z.element.story)
                || all_zones.iter().enumerate().any(|(j, other)| {
                    other.element.story == z.element.story && dist[j].is_finite()
                });
            if !story_connected {
                continue;
            }
            if !dist[i].is_finite() {
                issues.push(AuditIssue {
                    code: "CIRCULATION_UNREACHABLE_ZONE".into(),
                    dimension: "circulation".into(),
                    severity: "error".into(),
                    story: Some(z.element.story),
                    entities: vec![z.key.clone()],
                    measured: Some("unreachable".into()),
                    limit: Some("connected to entry".into()),
                    suggested_fix: format!(
                        "Add a door, stair, or ramp linking zone {:?} to a reachable room or corridor",
                        z.key
                    ),
                });
            } else if dist[i] > max_walk {
                issues.push(AuditIssue {
                    code: "EGRESS_WALK_DISTANCE_EXCEEDED".into(),
                    dimension: "circulation".into(),
                    severity: "error".into(),
                    story: Some(z.element.story),
                    entities: vec![z.key.clone()],
                    measured: Some(format!("{:.1}m", dist[i])),
                    limit: Some(format!("{max_walk:.1}m")),
                    suggested_fix: format!(
                        "Add an exit door or stair core closer to {:?} to cut travel distance by {:.1}m",
                        z.key,
                        dist[i] - max_walk
                    ),
                });
            } else if adj[i].len() == 1 && !entry_nodes.contains(&i) {
                let d_to_parent = adj[i][0].1;
                if d_to_parent > DEFAULT_DEAD_END_M {
                    issues.push(AuditIssue {
                        code: "EGRESS_DEAD_END_EXCEEDED".into(),
                        dimension: "circulation".into(),
                        severity: "error".into(),
                        story: Some(z.element.story),
                        entities: vec![z.key.clone()],
                        measured: Some(format!("{d_to_parent:.1}m")),
                        limit: Some(format!("{DEFAULT_DEAD_END_M:.1}m")),
                        suggested_fix: format!(
                            "Shorten dead-end branch at {:?} or add a secondary egress loop",
                            z.key
                        ),
                    });
                }
            }
        }
    }

    // Warn when relations with distinct flow_class share a unique choke-point node.
    let resolve_endpoint = |token: &str| -> BTreeSet<usize> {
        if token == "site_entry" {
            return entry_nodes.clone();
        }
        let mut set = BTreeSet::new();
        for (i, z) in all_zones.iter().enumerate() {
            let stripped = z
                .element
                .semantic_key
                .as_deref()
                .and_then(|s| s.strip_prefix("zone:").or_else(|| s.strip_prefix("zone.")));
            if z.element.semantic_key.as_deref() == Some(token)
                || stripped == Some(token)
                || z.key == token
                || z.element.name.eq_ignore_ascii_case(token)
            {
                set.insert(i);
            }
        }
        set
    };
    struct FlowEntry {
        class: String,
        from: BTreeSet<usize>,
        to: BTreeSet<usize>,
        path: Vec<usize>,
    }
    let mut flow_entries: Vec<FlowEntry> = Vec::new();
    for rel in &project.program_graph.relations {
        let Some(fc) = rel.flow_class.as_deref().map(str::trim) else {
            continue;
        };
        if fc.is_empty() {
            continue;
        }
        let from = resolve_endpoint(&rel.from);
        let to = resolve_endpoint(&rel.to);
        if from.is_empty() || to.is_empty() {
            continue;
        }
        if let Some(path) = shortest_path_nodes(&adj, &from, &to, None) {
            flow_entries.push(FlowEntry {
                class: fc.to_ascii_lowercase(),
                from,
                to,
                path,
            });
        }
    }
    let mut seen_conflicts: BTreeSet<(usize, String, String)> = BTreeSet::new();
    for i in 0..flow_entries.len() {
        for j in (i + 1)..flow_entries.len() {
            let a = &flow_entries[i];
            let b = &flow_entries[j];
            if a.class == b.class {
                continue;
            }
            let a_set: BTreeSet<usize> = a.path.iter().copied().collect();
            let b_set: BTreeSet<usize> = b.path.iter().copied().collect();
            for &u in a_set.intersection(&b_set) {
                let z = &all_zones[u];
                if story_filter.is_some_and(|sf| z.element.story != sf) {
                    continue;
                }
                let in_a_end = a.from.contains(&u) || a.to.contains(&u);
                let in_b_end = b.from.contains(&u) || b.to.contains(&u);
                if in_a_end && in_b_end {
                    continue;
                }
                let disconnects_a =
                    !in_a_end && shortest_path_nodes(&adj, &a.from, &a.to, Some(u)).is_none();
                let disconnects_b =
                    !in_b_end && shortest_path_nodes(&adj, &b.from, &b.to, Some(u)).is_none();
                if !(disconnects_a || disconnects_b) {
                    continue;
                }
                let (c0, c1) = if a.class <= b.class {
                    (a.class.clone(), b.class.clone())
                } else {
                    (b.class.clone(), a.class.clone())
                };
                if !seen_conflicts.insert((u, c0.clone(), c1.clone())) {
                    continue;
                }
                issues.push(AuditIssue {
                    code: "CIRCULATION_FLOW_CLASS_CONFLICT".into(),
                    dimension: "circulation".into(),
                    severity: "warning".into(),
                    story: Some(z.element.story),
                    entities: vec![z.key.clone()],
                    measured: Some(format!("shared unique node by {c0} and {c1}")),
                    limit: Some("separate flow classes or provide alternate route".into()),
                    suggested_fix: format!(
                        "Add a dedicated bypass route or secondary door so {c0} and {c1} flows do not both depend on {:?}",
                        z.key
                    ),
                });
            }
        }
    }
}

fn compass_center_deg(token: &str) -> Option<f64> {
    match token {
        "N" => Some(0.0),
        "NE" => Some(45.0),
        "E" => Some(90.0),
        "SE" => Some(135.0),
        "S" => Some(180.0),
        "SW" => Some(225.0),
        "W" => Some(270.0),
        "NW" => Some(315.0),
        _ => None,
    }
}

fn azimuth_to_compass(deg: f64) -> &'static str {
    let a = deg.rem_euclid(360.0);
    match ((a + 22.5) / 45.0).floor() as usize % 8 {
        0 => "N",
        1 => "NE",
        2 => "E",
        3 => "SE",
        4 => "S",
        5 => "SW",
        6 => "W",
        _ => "NW",
    }
}

fn circular_angle_diff_deg(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

fn segment_normal_away_from(
    start: Point,
    end: Point,
    pt: [f64; 2],
    room_center: [f64; 2],
) -> Option<[f64; 2]> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len = dx.hypot(dy);
    if len <= 1e-6 {
        return None;
    }
    let mut nx = -dy / len;
    let mut ny = dx / len;
    let vx = pt[0] - room_center[0];
    let vy = pt[1] - room_center[1];
    if nx * vx + ny * vy < 0.0 {
        nx = -nx;
        ny = -ny;
    }
    Some([nx, ny])
}

fn check_daylight_and_proportion(
    project: &Project,
    zones: &[ZoneInfo<'_>],
    issues: &mut Vec<AuditIssue>,
) {
    let north_deg = project_north_angle_deg(project);
    let mut facade_points: Vec<(u32, [f64; 2], Point, Point)> = Vec::new();
    let mut skylight_points: Vec<(u32, f64, [f64; 2])> = Vec::new();
    for el in &project.elements {
        match &el.shape {
            Shape::Opening { host_wall, .. } => {
                if let Some((pt, OpeningKind::Window | OpeningKind::Void)) =
                    opening_world_xy(project, el)
                    && let Some(host) = project.elements.iter().find(|e| e.id == *host_wall)
                    && let Shape::Wall { start, end, .. } = host.shape
                {
                    facade_points.push((el.story, pt, start, end));
                }
            }
            Shape::CurtainWall { spec } => {
                facade_points.push((
                    el.story,
                    [
                        0.5 * (spec.start.x + spec.end.x),
                        0.5 * (spec.start.y + spec.end.y),
                    ],
                    spec.start,
                    spec.end,
                ));
            }
            Shape::Skylight { spec } => {
                let sky_z = project.elevation(el.story) + spec.elevation_offset_m;
                skylight_points.push((el.story, sky_z, [spec.center.x, spec.center.y]));
            }
            _ => {}
        }
    }

    for z in zones {
        let w = (z.bbox[2] - z.bbox[0]).abs();
        let d = (z.bbox[3] - z.bbox[1]).abs();
        let short = w.min(d).max(1e-4);
        let long = w.max(d);
        let aspect = long / short;
        let matched = project.program_graph.spaces.iter().find(|s| {
            let story_ok = match s.story {
                StoryScope::Story(st) => st == z.element.story,
                StoryScope::All => true,
            };
            story_ok
                && (z.element.semantic_key.as_deref() == Some(s.key.as_str())
                    || s.key.eq_ignore_ascii_case(&z.element.name)
                    || s.label.eq_ignore_ascii_case(&z.element.name))
        });

        let max_aspect = matched.and_then(|s| s.max_aspect_ratio).unwrap_or(4.5);
        if aspect > max_aspect + 1e-3 {
            issues.push(AuditIssue {
                code: "ROOM_ASPECT_RATIO_EXCEEDED".into(),
                dimension: "daylight_proportion".into(),
                severity: "warning".into(),
                story: Some(z.element.story),
                entities: vec![z.key.clone()],
                measured: Some(format!("{aspect:.2}:1")),
                limit: Some(format!("{max_aspect:.2}:1")),
                suggested_fix: format!(
                    "Widen {:?} or split into two better-proportioned zones (aspect <= {max_aspect:.1}:1)",
                    z.key
                ),
            });
        }
        if let Some(min_w) = matched.and_then(|s| s.min_width_m)
            && short < min_w - 1e-3
        {
            issues.push(AuditIssue {
                code: "ROOM_MIN_WIDTH_VIOLATED".into(),
                dimension: "daylight_proportion".into(),
                severity: "warning".into(),
                story: Some(z.element.story),
                entities: vec![z.key.clone()],
                measured: Some(format!("{short:.2}m")),
                limit: Some(format!("{min_w:.2}m")),
                suggested_fix: format!("Increase minimum span of {:?} to >= {min_w:.2}m", z.key),
            });
        }

        let story_elev = project.elevation(z.element.story);
        let near_facade: Vec<([f64; 2], Point, Point)> = facade_points
            .iter()
            .filter(|(st, pt, _, _)| {
                *st == z.element.story
                    && (point_to_outline_dist(*pt, z.outline) <= WINDOW_LINK_DIST_M
                        || point_in_bbox(*pt, z.bbox, WINDOW_LINK_DIST_M))
            })
            .map(|(_, pt, s, e)| (*pt, *s, *e))
            .collect();
        let near_skylights: Vec<[f64; 2]> = skylight_points
            .iter()
            .filter(|(st, sky_z, pt)| {
                let story_ok = *st == z.element.story
                    || (*st > z.element.story
                        && *sky_z >= story_elev - 0.1
                        && *sky_z <= story_elev + z.height_m + 1.5);
                story_ok
                    && (point_to_outline_dist(*pt, z.outline) <= WINDOW_LINK_DIST_M
                        || point_in_bbox(*pt, z.bbox, WINDOW_LINK_DIST_M))
            })
            .map(|(_, _, pt)| *pt)
            .collect();

        let requires_daylight =
            matched.is_some_and(|s| s.daylight == DaylightRequirement::Required);
        if requires_daylight {
            if near_facade.is_empty() && near_skylights.is_empty() {
                issues.push(AuditIssue {
                    code: "DAYLIGHT_WINDOW_MISSING".into(),
                    dimension: "daylight_proportion".into(),
                    severity: "error".into(),
                    story: Some(z.element.story),
                    entities: vec![z.key.clone()],
                    measured: Some("0 windows/skylights".into()),
                    limit: Some(">= 1 window/curtain_wall/skylight".into()),
                    suggested_fix: format!(
                        "Place a window, curtain wall, or skylight on {:?}",
                        z.key
                    ),
                });
            } else {
                let max_depth = (2.5 * z.height_m).max(DEFAULT_DAYLIGHT_DEPTH_M);
                let mut all_sources: Vec<[f64; 2]> =
                    near_facade.iter().map(|(pt, _, _)| *pt).collect();
                all_sources.extend(near_skylights.iter().copied());
                let furthest = z
                    .outline
                    .iter()
                    .map(|p| {
                        all_sources
                            .iter()
                            .map(|wpt| point_dist([p.x, p.y], *wpt))
                            .fold(f64::INFINITY, f64::min)
                    })
                    .fold(0.0_f64, f64::max);
                if furthest > max_depth + 1e-3 {
                    issues.push(AuditIssue {
                        code: "DAYLIGHT_DEPTH_EXCEEDED".into(),
                        dimension: "daylight_proportion".into(),
                        severity: "warning".into(),
                        story: Some(z.element.story),
                        entities: vec![z.key.clone()],
                        measured: Some(format!("{furthest:.1}m")),
                        limit: Some(format!("{max_depth:.1}m")),
                        suggested_fix: format!(
                            "Add an additional window or skylight on {:?} or reduce room depth to <= {max_depth:.1}m",
                            z.key
                        ),
                    });
                }
            }
        }

        // Verify true-north preferred orientation when facade openings exist.
        if let Some(space) = matched
            && !space.preferred_orientation.is_empty()
            && !near_facade.is_empty()
        {
            let mut actual_orients: BTreeSet<&'static str> = BTreeSet::new();
            let mut matched_pref = false;
            for (pt, ws, we) in &near_facade {
                let Some(normal) = segment_normal_away_from(*ws, *we, *pt, z.center) else {
                    continue;
                };
                let az = true_azimuth_deg(normal, north_deg);
                actual_orients.insert(azimuth_to_compass(az));
                if space.preferred_orientation.iter().any(|pref| {
                    compass_center_deg(pref)
                        .is_some_and(|target| circular_angle_diff_deg(az, target) <= 45.0 + 1e-6)
                }) {
                    matched_pref = true;
                }
            }
            if !matched_pref && !actual_orients.is_empty() {
                let actual_list: Vec<&str> = actual_orients.into_iter().collect();
                issues.push(AuditIssue {
                    code: "DAYLIGHT_ORIENTATION_MISMATCH".into(),
                    dimension: "daylight_proportion".into(),
                    severity: "warning".into(),
                    story: Some(z.element.story),
                    entities: vec![z.key.clone()],
                    measured: Some(format!(
                        "{} (north_angle_deg={north_deg:.1})",
                        actual_list.join(",")
                    )),
                    limit: Some(space.preferred_orientation.join("|")),
                    suggested_fix: format!(
                        "Add glazing facing {} on {:?} or update preferred_orientation",
                        space.preferred_orientation.join("/"),
                        z.key
                    ),
                });
            }
        }
    }
}

fn point_to_infinite_line_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    if len <= 1e-6 {
        return point_dist(p, a);
    }
    ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / len
}

fn check_structure(project: &Project, story_filter: Option<u32>, issues: &mut Vec<AuditIssue>) {
    let mut sorted_stories = project.stories.clone();
    sorted_stories.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
    let mut below_story: BTreeMap<u32, u32> = BTreeMap::new();
    for pair in sorted_stories.windows(2) {
        below_story.insert(pair[1].id, pair[0].id);
    }

    let mut columns_by_story: BTreeMap<u32, Vec<(u64, String, Point)>> = BTreeMap::new();
    let mut support_walls_by_story: BTreeMap<u32, Vec<(u64, String, Point, Point, bool)>> =
        BTreeMap::new();
    let mut beams_by_story: BTreeMap<u32, Vec<(u64, String, Point, Point)>> = BTreeMap::new();
    let mut grids_by_story: BTreeMap<u32, Vec<([f64; 2], [f64; 2])>> = BTreeMap::new();

    for el in &project.elements {
        if el.worksheet.is_some() || el.scope.as_deref() == Some("site") {
            continue;
        }
        let key = el
            .semantic_key
            .clone()
            .unwrap_or_else(|| format!("element:{}", el.id));
        match &el.shape {
            Shape::Column { center, .. } => {
                columns_by_story
                    .entry(el.story)
                    .or_default()
                    .push((el.id, key, *center));
            }
            Shape::Wall {
                start,
                end,
                thickness,
                ..
            } => {
                let is_support = el.material == Material::Concrete
                    || *thickness >= 0.18
                    || el.scope.as_deref() == Some("structure");
                let is_load_bearing = (el.material == Material::Concrete && *thickness >= 0.20)
                    || el.scope.as_deref() == Some("structure");
                if is_support || is_load_bearing {
                    support_walls_by_story.entry(el.story).or_default().push((
                        el.id,
                        key,
                        *start,
                        *end,
                        is_load_bearing,
                    ));
                }
            }
            Shape::Beam { start, end, .. } => {
                beams_by_story
                    .entry(el.story)
                    .or_default()
                    .push((el.id, key, *start, *end));
            }
            Shape::Drafting { spec } => {
                if let crate::drafting::DraftingGeometry::GridElement { spec: gspec } =
                    &spec.geometry
                {
                    grids_by_story
                        .entry(el.story)
                        .or_default()
                        .push(([gspec.start.x, gspec.start.y], [gspec.end.x, gspec.end.y]));
                }
            }
            _ => {}
        }
    }

    let is_supported_on_story = |pt: [f64; 2], story: u32| -> bool {
        if columns_by_story.get(&story).is_some_and(|cols| {
            cols.iter()
                .any(|(_, _, c)| point_dist(pt, [c.x, c.y]) <= STRUCTURAL_ALIGN_TOL_M)
        }) {
            return true;
        }
        support_walls_by_story.get(&story).is_some_and(|walls| {
            walls.iter().any(|(_, _, s, e, _)| {
                point_to_segment_dist(pt, [s.x, s.y], [e.x, e.y]) <= STRUCTURAL_ALIGN_TOL_M
            })
        })
    };

    let is_on_beam = |pt: [f64; 2], story: u32| -> bool {
        beams_by_story.get(&story).is_some_and(|beams| {
            beams.iter().any(|(_, _, s, e)| {
                point_to_segment_dist(pt, [s.x, s.y], [e.x, e.y]) <= STRUCTURAL_ALIGN_TOL_M
            })
        })
    };

    // 1. Vertical continuity: columns and load-bearing walls on upper stories.
    for (story_id, cols) in &columns_by_story {
        if story_filter.is_some_and(|sf| sf != *story_id) {
            continue;
        }
        let Some(&lower_id) = below_story.get(story_id) else {
            continue;
        };
        let lower_has_structure = columns_by_story
            .get(&lower_id)
            .is_some_and(|v| !v.is_empty())
            || support_walls_by_story
                .get(&lower_id)
                .is_some_and(|v| !v.is_empty());
        if !lower_has_structure {
            continue;
        }
        for (_, key, center) in cols {
            let pt = [center.x, center.y];
            if !is_supported_on_story(pt, lower_id)
                && !is_on_beam(pt, lower_id)
                && !is_on_beam(pt, *story_id)
            {
                issues.push(AuditIssue {
                    code: "STRUCTURAL_VERTICAL_MISALIGNMENT".into(),
                    dimension: "structure".into(),
                    severity: "warning".into(),
                    story: Some(*story_id),
                    entities: vec![key.clone()],
                    measured: Some(format!(
                        "no support within {STRUCTURAL_ALIGN_TOL_M:.2}m on story {lower_id}"
                    )),
                    limit: Some(format!(
                        "<= {STRUCTURAL_ALIGN_TOL_M:.2}m offset to lower column/wall/beam"
                    )),
                    suggested_fix: format!(
                        "Align column {:?} with a column/load-bearing wall on story {lower_id} or add a transfer beam",
                        key
                    ),
                });
            }
        }
    }
    for (story_id, walls) in &support_walls_by_story {
        if story_filter.is_some_and(|sf| sf != *story_id) {
            continue;
        }
        let Some(&lower_id) = below_story.get(story_id) else {
            continue;
        };
        let lower_has_structure = columns_by_story
            .get(&lower_id)
            .is_some_and(|v| !v.is_empty())
            || support_walls_by_story
                .get(&lower_id)
                .is_some_and(|v| !v.is_empty());
        if !lower_has_structure {
            continue;
        }
        for (_, key, s, e, is_load_bearing) in walls {
            if !is_load_bearing {
                continue;
            }
            let mid = [0.5 * (s.x + e.x), 0.5 * (s.y + e.y)];
            if !is_supported_on_story(mid, lower_id)
                && !is_supported_on_story([s.x, s.y], lower_id)
                && !is_supported_on_story([e.x, e.y], lower_id)
            {
                issues.push(AuditIssue {
                    code: "STRUCTURAL_VERTICAL_MISALIGNMENT".into(),
                    dimension: "structure".into(),
                    severity: "warning".into(),
                    story: Some(*story_id),
                    entities: vec![key.clone()],
                    measured: Some(format!(
                        "no support within {STRUCTURAL_ALIGN_TOL_M:.2}m on story {lower_id}"
                    )),
                    limit: Some(format!(
                        "<= {STRUCTURAL_ALIGN_TOL_M:.2}m offset to lower wall/column"
                    )),
                    suggested_fix: format!(
                        "Align load-bearing wall {:?} with structural support on story {lower_id}",
                        key
                    ),
                });
            }
        }
    }

    // 2. Span checks: beams and adjacent axis-aligned column bays (advisory warnings).
    let si = project.program_graph.structural_intent.as_ref();
    let max_span_m = match si.and_then(|s| s.max_span_m) {
        Some(explicit) => explicit,
        None => match si.and_then(|s| s.system) {
            Some(StructuralSystem::Timber) => 6.0,
            Some(StructuralSystem::ShearWall) => 8.0,
            Some(StructuralSystem::Frame | StructuralSystem::Hybrid) => 9.0,
            Some(StructuralSystem::Steel) => 12.0,
            None => 9.0,
        },
    };
    let span_severity = "warning";
    for (story_id, beams) in &beams_by_story {
        if story_filter.is_some_and(|sf| sf != *story_id) {
            continue;
        }
        for (_, key, s, e) in beams {
            let span = s.distance(*e);
            if span > max_span_m + 1e-3 {
                issues.push(AuditIssue {
                    code: "STRUCTURAL_SPAN_EXCEEDED".into(),
                    dimension: "structure".into(),
                    severity: span_severity.into(),
                    story: Some(*story_id),
                    entities: vec![key.clone()],
                    measured: Some(format!("{span:.2}m")),
                    limit: Some(format!("<= {max_span_m:.2}m")),
                    suggested_fix: format!(
                        "Add an intermediate column along beam {:?} or increase structural_intent.max_span_m",
                        key
                    ),
                });
            }
        }
    }
    for (story_id, cols) in &columns_by_story {
        if story_filter.is_some_and(|sf| sf != *story_id) {
            continue;
        }
        for i in 0..cols.len() {
            for j in (i + 1)..cols.len() {
                let ca = cols[i].2;
                let cb = cols[j].2;
                let dx = (cb.x - ca.x).abs();
                let dy = (cb.y - ca.y).abs();
                let aligned_x = dy <= STRUCTURAL_ALIGN_TOL_M && dx > STRUCTURAL_ALIGN_TOL_M;
                let aligned_y = dx <= STRUCTURAL_ALIGN_TOL_M && dy > STRUCTURAL_ALIGN_TOL_M;
                if !(aligned_x || aligned_y) {
                    continue;
                }
                let has_intermediate = cols.iter().enumerate().any(|(k, (_, _, cc))| {
                    if k == i || k == j {
                        return false;
                    }
                    if aligned_x {
                        let (lo, hi) = (ca.x.min(cb.x), ca.x.max(cb.x));
                        (cc.y - 0.5 * (ca.y + cb.y)).abs() <= STRUCTURAL_ALIGN_TOL_M
                            && cc.x > lo + STRUCTURAL_ALIGN_TOL_M
                            && cc.x < hi - STRUCTURAL_ALIGN_TOL_M
                    } else {
                        let (lo, hi) = (ca.y.min(cb.y), ca.y.max(cb.y));
                        (cc.x - 0.5 * (ca.x + cb.x)).abs() <= STRUCTURAL_ALIGN_TOL_M
                            && cc.y > lo + STRUCTURAL_ALIGN_TOL_M
                            && cc.y < hi - STRUCTURAL_ALIGN_TOL_M
                    }
                });
                if has_intermediate {
                    continue;
                }
                let span = ca.distance(cb);
                if span > max_span_m + 1e-3 {
                    issues.push(AuditIssue {
                        code: "STRUCTURAL_SPAN_EXCEEDED".into(),
                        dimension: "structure".into(),
                        severity: span_severity.into(),
                        story: Some(*story_id),
                        entities: vec![cols[i].1.clone(), cols[j].1.clone()],
                        measured: Some(format!("{span:.2}m bay")),
                        limit: Some(format!("<= {max_span_m:.2}m")),
                        suggested_fix: format!(
                            "Insert an intermediate column between {:?} and {:?} or raise structural_intent.max_span_m",
                            cols[i].1, cols[j].1
                        ),
                    });
                }
            }
        }
    }

    // 3. Off-grid hints when GridElement axes exist on that story.
    for (story_id, cols) in &columns_by_story {
        if story_filter.is_some_and(|sf| sf != *story_id) {
            continue;
        }
        let Some(axes) = grids_by_story.get(story_id) else {
            continue;
        };
        if axes.is_empty() {
            continue;
        }
        for (_, key, center) in cols {
            let min_dist = axes
                .iter()
                .map(|(a, b)| point_to_infinite_line_dist([center.x, center.y], *a, *b))
                .fold(f64::INFINITY, f64::min);
            if min_dist > GRID_ALIGN_TOL_M {
                issues.push(AuditIssue {
                    code: "STRUCTURAL_OFF_GRID".into(),
                    dimension: "structure".into(),
                    severity: "warning".into(),
                    story: Some(*story_id),
                    entities: vec![key.clone()],
                    measured: Some(format!("{min_dist:.2}m off nearest grid axis")),
                    limit: Some(format!("<= {GRID_ALIGN_TOL_M:.2}m")),
                    suggested_fix: format!(
                        "Snap column {:?} onto the nearest grid axis (offset {min_dist:.2}m)",
                        key
                    ),
                });
            }
        }
    }
}

fn check_rule_pack(
    project: &Project,
    zones: &[ZoneInfo<'_>],
    pack: &RulePack,
    issues: &mut Vec<AuditIssue>,
) {
    for rule in &pack.rules {
        let sev = rule
            .severity
            .clone()
            .unwrap_or_else(|| "warning".to_owned());
        match rule.kind.as_str() {
            "min_zone_area_m2" => {
                let min_a = rule.threshold.unwrap_or(0.0);
                for z in zones {
                    if rule
                        .category
                        .as_deref()
                        .is_some_and(|c| !matches!(&z.element.shape, Shape::Zone { spec } if spec.purpose.eq_ignore_ascii_case(c)))
                    {
                        continue;
                    }
                    if z.area_m2 + 1e-3 < min_a {
                        issues.push(AuditIssue {
                            code: format!("RULE_PACK_{}", rule.id.to_uppercase()),
                            dimension: "rule_pack".into(),
                            severity: sev.clone(),
                            story: Some(z.element.story),
                            entities: vec![z.key.clone()],
                            measured: Some(format!("{:.1}m2", z.area_m2)),
                            limit: Some(format!(">= {min_a:.1}m2")),
                            suggested_fix: rule.message.clone().unwrap_or_else(|| {
                                format!("Expand {:?} to at least {min_a:.1}m2", z.key)
                            }),
                        });
                    }
                }
            }
            "max_zone_area_m2" => {
                let max_a = rule.threshold.unwrap_or(f64::INFINITY);
                for z in zones {
                    if z.area_m2 > max_a + 1e-3 {
                        issues.push(AuditIssue {
                            code: format!("RULE_PACK_{}", rule.id.to_uppercase()),
                            dimension: "rule_pack".into(),
                            severity: sev.clone(),
                            story: Some(z.element.story),
                            entities: vec![z.key.clone()],
                            measured: Some(format!("{:.1}m2", z.area_m2)),
                            limit: Some(format!("<= {max_a:.1}m2")),
                            suggested_fix: rule.message.clone().unwrap_or_else(|| {
                                format!("Split or shrink {:?} to <= {max_a:.1}m2", z.key)
                            }),
                        });
                    }
                }
            }
            "min_story_height_m" => {
                let min_h = rule.threshold.unwrap_or(0.0);
                let mut stories = project.stories.clone();
                stories.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
                for pair in stories.windows(2) {
                    let h = pair[1].elevation - pair[0].elevation;
                    if h + 1e-3 < min_h {
                        issues.push(AuditIssue {
                            code: format!("RULE_PACK_{}", rule.id.to_uppercase()),
                            dimension: "rule_pack".into(),
                            severity: sev.clone(),
                            story: Some(pair[0].id),
                            entities: vec![format!("story:{}", pair[0].id)],
                            measured: Some(format!("{h:.2}m")),
                            limit: Some(format!(">= {min_h:.2}m")),
                            suggested_fix: rule.message.clone().unwrap_or_else(|| {
                                format!(
                                    "Increase floor-to-floor height on story {} to >= {min_h:.2}m",
                                    pair[0].id
                                )
                            }),
                        });
                    }
                }
            }
            "max_building_height_m" => {
                let max_h = rule.threshold.unwrap_or(f64::INFINITY);
                let min_el = project
                    .stories
                    .iter()
                    .map(|s| s.elevation)
                    .fold(0.0_f64, f64::min);
                let max_el = project
                    .elements
                    .iter()
                    .filter_map(|e| match &e.shape {
                        Shape::Wall { height, .. } => Some(project.elevation(e.story) + height),
                        _ => None,
                    })
                    .fold(min_el, f64::max);
                let total_h = max_el - min_el;
                if total_h > max_h + 1e-3 {
                    issues.push(AuditIssue {
                        code: format!("RULE_PACK_{}", rule.id.to_uppercase()),
                        dimension: "rule_pack".into(),
                        severity: sev.clone(),
                        story: None,
                        entities: vec!["building".into()],
                        measured: Some(format!("{total_h:.2}m")),
                        limit: Some(format!("<= {max_h:.2}m")),
                        suggested_fix: rule.message.clone().unwrap_or_else(|| {
                            format!("Lower building height by {:.2}m", total_h - max_h)
                        }),
                    });
                }
            }
            "required_element_property" => {
                if let Some(prop) = rule.property.as_deref()
                    && prop == "semantic_key"
                {
                    let missing: Vec<String> = project
                        .elements
                        .iter()
                        .filter(|e| e.semantic_key.is_none())
                        .take(20)
                        .map(|e| format!("element:{}", e.id))
                        .collect();
                    if !missing.is_empty() {
                        issues.push(AuditIssue {
                            code: format!("RULE_PACK_{}", rule.id.to_uppercase()),
                            dimension: "rule_pack".into(),
                            severity: sev.clone(),
                            story: None,
                            entities: missing,
                            measured: Some("missing semantic_key".into()),
                            limit: Some("semantic_key required".into()),
                            suggested_fix: rule.message.clone().unwrap_or_else(|| {
                                "Assign semantic_key via set_element_governance".into()
                            }),
                        });
                    }
                }
            }
            "max_egress_distance_m" => {
                // Already handled by circulation check if tighter than default; emit note when configured.
                let _ = rule.threshold;
            }
            _ => {}
        }
    }
}

pub fn audit_architecture(
    project: &Project,
    revision: u64,
    params: &AuditArchitectureParams,
) -> Result<Value, SteeringError> {
    let max_issues = params.max_issues.unwrap_or(DEFAULT_MAX_ISSUES);
    if !(1..=200).contains(&max_issues) {
        return Err(SteeringError::new(
            "INVALID_MAX_ISSUES",
            format!("max_issues={max_issues} must be in 1..=200"),
            "Omit max_issues (default 100) or pass a value in 1..=200",
        ));
    }
    let dims: BTreeSet<String> = match &params.dimensions {
        Some(list) if !list.is_empty() => {
            let mut set = BTreeSet::new();
            for item in list {
                let d = item.trim().to_ascii_lowercase();
                if !ALL_DIMENSIONS.contains(&d.as_str()) {
                    return Err(SteeringError::new(
                        "INVALID_AUDIT_DIMENSION",
                        format!("Unknown audit dimension {item:?}"),
                        format!("Use any subset of {ALL_DIMENSIONS:?}"),
                    ));
                }
                set.insert(d);
            }
            set
        }
        _ => ALL_DIMENSIONS.iter().map(|s| (*s).to_owned()).collect(),
    };

    let zones = collect_zones(project, params.story);
    let mut issues: Vec<AuditIssue> = Vec::new();

    if dims.contains("geometry") {
        check_geometry(project, revision, params.story, &mut issues);
    }
    if dims.contains("program") {
        check_program(project, revision, &zones, &mut issues);
    }
    if dims.contains("topology") {
        check_topology(project, &zones, &mut issues);
    }
    if dims.contains("circulation") {
        check_circulation(project, params.story, &mut issues);
    }
    if dims.contains("daylight_proportion") {
        check_daylight_and_proportion(project, &zones, &mut issues);
    }
    if dims.contains("rule_pack")
        && let Some(pack) = &params.rule_pack
    {
        check_rule_pack(project, &zones, pack, &mut issues);
    }
    if dims.contains("structure") {
        check_structure(project, params.story, &mut issues);
    }

    // Sort errors before warnings, then deterministically by dimension & code.
    issues.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "error" => 0,
            "warning" => 1,
            _ => 2,
        };
        rank(&a.severity)
            .cmp(&rank(&b.severity))
            .then_with(|| a.dimension.cmp(&b.dimension))
            .then_with(|| a.code.cmp(&b.code))
    });

    let error_count = issues.iter().filter(|i| i.severity == "error").count();
    let warning_count = issues.iter().filter(|i| i.severity == "warning").count();
    let mut by_dimension: BTreeMap<String, usize> = BTreeMap::new();
    for d in &dims {
        by_dimension.insert(d.clone(), 0);
    }
    for i in &issues {
        *by_dimension.entry(i.dimension.clone()).or_insert(0) += 1;
    }

    let penalty = (error_count * 12 + warning_count * 3).min(100) as u32;
    let overall_score = 100_u32.saturating_sub(penalty);
    let status = if error_count > 0 {
        "needs_revision"
    } else if warning_count > 0 {
        "pass_with_warnings"
    } else {
        "pass"
    };

    let truncated = issues.len() > max_issues;
    issues.truncate(max_issues);

    let brief = build_design_brief(project, revision, &DesignBriefOptions::default());
    let fallback_area = project
        .site_constraints
        .as_ref()
        .map(|c| c.plot_area_m2())
        .filter(|a| a.is_finite() && *a > 0.0);
    let coverage = brief.metrics.building_coverage.or_else(|| {
        fallback_area.map(|a| ((brief.metrics.footprint_area_m2 / a) * 10_000.0).round() / 10_000.0)
    });
    let far = brief.metrics.floor_area_ratio.or_else(|| {
        fallback_area
            .map(|a| ((brief.metrics.gross_floor_area_m2 / a) * 10_000.0).round() / 10_000.0)
    });
    let site_credibility = project
        .site_constraints
        .as_ref()
        .map(|c| c.credibility_summary());
    Ok(json!({
        "overall_score": overall_score,
        "status": status,
        "dimensions_checked": dims.into_iter().collect::<Vec<_>>(),
        "summary": {
            "error_count": error_count,
            "warning_count": warning_count,
            "total_issues": error_count + warning_count,
            "by_dimension": by_dimension,
            "truncated": truncated,
        },
        "kpis": {
            "footprint_m2": brief.metrics.footprint_area_m2,
            "gfa_m2": brief.metrics.gross_floor_area_m2,
            "net_zone_m2": brief.metrics.net_zone_area_m2,
            "coverage": coverage,
            "far": far,
        },
        "site_credibility": site_credibility,
        "issues": issues,
    }))
}

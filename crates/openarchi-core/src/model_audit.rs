//! Pure read-only BIM geometry audit for Agents: deterministic architectural
//! QA findings computed from the project's authoritative derived geometry.
//! No model write, revision change, selection change, undo/history change,
//! recovery write or window focus occurs. The command is discovered through
//! `describe_command`, never added to the aggregate `get_native_schema`.
use crate::derivation_cache::{DerivationCache, GeometrySource};
use crate::geometry;
use crate::model::{Element, Point, Project, Shape};
use glam::DVec3;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::BTreeMap;

pub const DEFAULT_MAX_FINDINGS: usize = 100;
pub const MIN_FINDINGS: usize = 1;
pub const MAX_FINDINGS: usize = 200;

const OVERLAP_RATIO_THRESHOLD: f64 = 0.50;
const BBOX_OVERLAP_EPS_M: f64 = 0.02;
const CLASH_DEPTH_THRESHOLD_M: f64 = 0.05;
const CLASH_Z_OVERLAP_THRESHOLD_M: f64 = 0.10;
const OPENING_BLOCK_OVERLAP_M: f64 = 0.02;
const BELOW_BASE_TOLERANCE_M: f64 = 0.02;
const FLOATING_VERTICAL_TOLERANCE_M: f64 = 0.05;
const FRAGMENT_WALL_LENGTH_M: f64 = 0.15;
const AREA_EPS_M2: f64 = 1e-4;

// Architectural-profile (P5-B) thresholds. Keep these values in sync with
// `description().checks` and the acceptance report.
const BEAM_WALL_Z_MIN_M: f64 = 0.02;
const BEAM_PROTRUSION_MIN_M: f64 = 0.02;
const BEAM_PROTRUSION_MAX_M: f64 = 0.50;
const BEAM_SLAB_OVERLAP_MIN_M2: f64 = 0.02;
const COLUMN_WALL_Z_MIN_M: f64 = 0.10;
const COLUMN_WALL_OVERLAP_MIN: f64 = 0.05;
const COLUMN_WALL_OVERLAP_MAX: f64 = 0.90;
const RAMP_ENDPOINT_NEAR_M: f64 = 0.25;
const RAMP_ENDPOINT_STEP_TOL_M: f64 = 0.03;
const RAMP_SLAB_STEP_MIN_M: f64 = 0.05;
const RAMP_SLAB_STEP_MAX_M: f64 = 0.45;
const WALL_ENDPOINT_Z_MIN_M: f64 = 0.10;
const WALL_GAP_MIN_M: f64 = 0.005;
const WALL_GAP_MAX_M: f64 = 0.12;
const CURTAIN_BEAM_Z_MIN_M: f64 = 0.02;
const CURTAIN_BEAM_XY_MIN_M2: f64 = 0.02 * 0.02;
const ROOF_EDGE_MIN_ELEVATION_ABOVE_BASE_M: f64 = 2.0;
const ROOF_EDGE_HOLE_MIN_AREA_M2: f64 = 4.0;
const ROOF_EDGE_MIN_EXPOSED_M: f64 = 3.0;
const ROOF_EDGE_PROTECTION_RADIUS_M: f64 = 0.40;
const ROOF_EDGE_PROTECTION_HEIGHT_M: f64 = 0.60;
const ROOF_EDGE_PROTECTION_FOOT_TOL_M: f64 = 0.10;
const ROOF_EDGE_SAMPLE_STEP_M: f64 = 0.02;

/// Rule set requested for a read-only model audit. `Standard` is the default
/// (and an omitted profile is treated as `Standard`); `Core` preserves the
/// original six-rule contract.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditProfile {
    Core,
    #[default]
    Standard,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    /// Optional story filter: only findings on or spanning this story are returned.
    #[serde(default)]
    pub story: Option<u32>,
    /// Maximum returned findings in 1..=200; default 100.
    #[serde(default)]
    #[schemars(range(min = 1, max = 200))]
    pub max_findings: Option<usize>,
    /// When true, the host asynchronously selects the unique element ids of
    /// the returned findings through the existing read-only selection
    /// mechanism. Never persists, never changes revision/dirty/undo history.
    #[serde(default)]
    pub highlight_findings: bool,
    /// Rule set: omitted/`standard` runs all twelve checks; `core` runs only the
    /// original six checks.
    #[serde(default)]
    pub profile: Option<AuditProfile>,
}

/// Read-only highlight request: select audit finding element ids without any
/// write authorization, model mutation or revision change.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HighlightRequest {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    /// Element ids to select (1..=256 unique existing ids).
    #[schemars(length(min = 1, max = 256))]
    pub element_ids: Vec<u64>,
}

/// Extract the unique element ids referenced by audit findings (in report
/// order). Used by the host-owned highlight path without re-auditing.
pub fn finding_element_ids(report: &Value) -> Vec<u64> {
    let mut ids = Vec::new();
    if let Some(findings) = report["findings"].as_array() {
        for finding in findings {
            if let Some(elements) = finding["element_ids"].as_array() {
                for id in elements.iter().filter_map(Value::as_u64) {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
        }
    }
    ids
}

/// Structured failure returned by the audit module; the IPC handler maps this
/// to the existing `{error:{code,message}}` transport envelope.
#[derive(Clone, Debug)]
pub struct AuditError {
    pub code: &'static str,
    pub message: String,
}

impl AuditError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "INVALID_AUDIT_REQUEST",
            message: message.into(),
        }
    }
    pub fn response(self) -> Value {
        json!({"error":{"code":self.code,"message":self.message}})
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Wall,
    Column,
    Slab,
    Ramp,
    Stair,
    Beam,
    Roof,
    CurtainWall,
    Railing,
    Opening,
    ConceptMass,
    Other,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Wall => "Wall",
            Self::Column => "Column",
            Self::Slab => "Slab",
            Self::Ramp => "Ramp",
            Self::Stair => "Stair",
            Self::Beam => "Beam",
            Self::Roof => "Roof",
            Self::CurtainWall => "Curtain Wall",
            Self::Railing => "Railing",
            Self::Opening => "Opening",
            Self::ConceptMass => "Concept mass",
            Self::Other => "Element",
        }
    }
    fn is_overlap_solid(self) -> bool {
        matches!(
            self,
            Self::Wall
                | Self::Column
                | Self::Slab
                | Self::Ramp
                | Self::Stair
                | Self::Beam
                | Self::Roof
        )
    }
    fn is_support(self) -> bool {
        matches!(
            self,
            Self::Slab
                | Self::Beam
                | Self::Wall
                | Self::Column
                | Self::Roof
                | Self::Ramp
                | Self::ConceptMass
        )
    }
    fn is_base_checked(self) -> bool {
        matches!(
            self,
            Self::Wall | Self::Column | Self::Ramp | Self::Stair | Self::CurtainWall
        )
    }
}

fn kind_of(element: &Element) -> Kind {
    match element.shape {
        Shape::Wall { .. } => Kind::Wall,
        Shape::Column { .. } => Kind::Column,
        Shape::Slab { .. } => Kind::Slab,
        Shape::Ramp { .. } => Kind::Ramp,
        Shape::Stair { .. } => Kind::Stair,
        Shape::Beam { .. } => Kind::Beam,
        Shape::Roof { .. } => Kind::Roof,
        Shape::CurtainWall { .. } => Kind::CurtainWall,
        Shape::Railing { .. } => Kind::Railing,
        Shape::Opening { .. } => Kind::Opening,
        Shape::ConceptMass { .. } => Kind::ConceptMass,
        _ => Kind::Other,
    }
}

#[derive(Clone, Debug)]
struct WallInfo {
    start: Point,
    end: Point,
    body_lo: f64,
    body_hi: f64,
    z_lo: f64,
    z_hi: f64,
    length: f64,
}

#[derive(Clone, Debug)]
struct OpeningInfo {
    host_wall: u64,
}

#[derive(Clone, Debug)]
struct BeamInfo {
    start: Point,
    end: Point,
    start_top: f64,
    height: f64,
    slant_angle: f64,
    arc: Option<crate::model::ArcSegment>,
}

#[derive(Clone, Debug)]
struct RampInfo {
    start: Point,
    end: Point,
    start_top: f64,
    end_top: f64,
}

#[derive(Clone, Debug)]
struct PlanRegion {
    top_z: f64,
    area: f64,
    /// Outer ring followed by zero or more hole rings (tessellated plan paths).
    rings: Vec<Vec<Point>>,
}

#[derive(Clone, Debug)]
struct CurtainPart {
    footprint: Vec<Point>,
    z_lo: f64,
    z_hi: f64,
    xy_lo: Point,
    xy_hi: Point,
}

#[derive(Clone, Debug)]
struct CurtainInfo {
    start: Point,
    end: Point,
    parts: Vec<CurtainPart>,
}

#[derive(Clone, Debug)]
struct RailingInfo {
    start: Point,
    end: Point,
    half_width: f64,
}

#[derive(Clone, Debug)]
struct Record {
    id: u64,
    name: String,
    story: u32,
    story_elevation: f64,
    kind: Kind,
    lo: DVec3,
    hi: DVec3,
    footprint: Vec<Point>,
    wall: Option<WallInfo>,
    beam: Option<BeamInfo>,
    ramp: Option<RampInfo>,
    slab: Option<PlanRegion>,
    roof: Option<PlanRegion>,
    curtain: Option<CurtainInfo>,
    railing: Option<RailingInfo>,
    circulation_triangles: Option<Vec<[DVec3; 3]>>,
    opening: Option<OpeningInfo>,
    /// Governance scope label (`Element.scope`), e.g. `canopy` / `non_walkable`.
    scope: Option<String>,
    /// Slab/ConceptMass marked to stay out of GFA/roof-edge walkability statistics.
    excluded_from_gfa: bool,
    /// Authored bottom offset for base-elevation checks (0 when absent).
    authored_bottom_offset: Option<f64>,
    /// Normal sloped-slab soffit drop below the story base for a Stair. A
    /// straight Stair has no `bottom_offset` field; this is its theoretical
    /// allowance, not a user-authored penetration.
    stair_soffit_drop: f64,
}

impl Record {
    fn center_xy(&self) -> Point {
        Point::new((self.lo.x + self.hi.x) * 0.5, (self.lo.y + self.hi.y) * 0.5)
    }
    fn footprint_area(&self) -> f64 {
        geometry::polygon_area(&self.footprint).abs()
    }
}

fn round4(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let rounded = (value * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

fn footprint_rect(lo: DVec3, hi: DVec3) -> Vec<Point> {
    vec![
        Point::new(lo.x, lo.y),
        Point::new(hi.x, lo.y),
        Point::new(hi.x, hi.y),
        Point::new(lo.x, hi.y),
    ]
}

fn build_records(project: &Project) -> (Vec<Record>, usize) {
    let mut cache = DerivationCache::default();
    let Ok(mut read) = cache.read(project, 0, 0) else {
        return (Vec::new(), 0);
    };
    let mut elements: Vec<&Element> = project
        .elements
        .iter()
        .filter(|element| {
            element.worksheet.is_none()
                && project
                    .plan_options
                    .element_visible(element, &project.layers)
        })
        .collect();
    elements.sort_by_key(|element| element.id);
    let mut records = Vec::new();
    let mut audited = 0usize;
    for element in elements {
        let Ok(handle) = read.source(element.id) else {
            continue;
        };
        let source = handle.source.as_ref();
        let Some([b0, b1]) = source.display_bounds() else {
            continue;
        };
        let lo = b0.min(b1);
        let hi = b0.max(b1);
        if !lo.is_finite() || !hi.is_finite() {
            continue;
        }
        audited += 1;
        let kind = kind_of(element);
        let footprint = match source.plan_outer_outline() {
            Ok(outline) if outline.len() >= 3 => outline.into_owned(),
            _ => footprint_rect(lo, hi),
        };
        let story_elevation = project.elevation(element.story);
        let wall = match &element.shape {
            Shape::Wall {
                start,
                end,
                thickness,
                height,
            } => {
                let (z_lo, z_hi) = crate::wall_solid::vertical_range(project, element)
                    .unwrap_or((story_elevation, story_elevation + *height));
                let offset = element
                    .wall_settings
                    .as_ref()
                    .map_or(0.0, |settings| settings.body_offset(*thickness));
                Some(WallInfo {
                    start: *start,
                    end: *end,
                    body_lo: offset - thickness * 0.5,
                    body_hi: offset + thickness * 0.5,
                    z_lo,
                    z_hi,
                    length: crate::wall_geometry::reference_length(element),
                })
            }
            _ => None,
        };
        let circulation_triangles = match (kind, source) {
            (Kind::Ramp, crate::derivation_cache::GeometrySource::Ramp(g)) => {
                Some(g.geometry.source.triangles.clone())
            }
            (Kind::Stair, crate::derivation_cache::GeometrySource::Stair(g)) => {
                Some(g.geometry.source.triangles.clone())
            }
            _ => None,
        };
        let opening = match &element.shape {
            Shape::Opening { host_wall, .. } => Some(OpeningInfo {
                host_wall: *host_wall,
            }),
            _ => None,
        };
        let beam = match (kind, source) {
            (Kind::Beam, GeometrySource::Beam(g)) => {
                let p = g.geometry.parameters();
                Some(BeamInfo {
                    start: p.start,
                    end: p.end,
                    start_top: p.start_top,
                    height: p.height,
                    slant_angle: p.slant_angle,
                    arc: p.arc,
                })
            }
            _ => None,
        };
        let ramp = match (kind, source) {
            (Kind::Ramp, GeometrySource::Ramp(g)) => {
                let spec = g.geometry.parameters();
                let base = story_elevation + spec.bottom_offset;
                let start_top = base + spec.slab_thickness;
                let end_top = base
                    + if spec.total_rise > 0.0 {
                        spec.total_rise
                    } else {
                        spec.slab_thickness
                    };
                Some(RampInfo {
                    start: spec.start,
                    end: spec.end,
                    start_top,
                    end_top,
                })
            }
            _ => None,
        };
        let slab = match (kind, source) {
            (Kind::Slab, GeometrySource::Slab(g)) => Some(PlanRegion {
                top_z: g.bounds[1].z,
                area: g.plan_area_m2,
                rings: g.plan_paths.clone(),
            }),
            _ => None,
        };
        let roof = match (kind, source) {
            (Kind::Roof, GeometrySource::Roof(g)) => Some(PlanRegion {
                top_z: g.geometry.bounds[1].z,
                area: g.geometry.plan_area_m2,
                rings: g.geometry.plan_paths.clone(),
            }),
            _ => None,
        };
        let curtain = match (kind, source) {
            (Kind::CurtainWall, GeometrySource::CurtainWall(g)) => {
                let spec = match &element.shape {
                    Shape::CurtainWall { spec } => spec,
                    _ => unreachable!(),
                };
                Some(CurtainInfo {
                    start: spec.start,
                    end: spec.end,
                    parts: g
                        .geometry
                        .components
                        .iter()
                        .filter(|component| component.plan_path.len() >= 3)
                        .map(|component| CurtainPart {
                            footprint: component.plan_path.clone(),
                            z_lo: component.bounds[0].z,
                            z_hi: component.bounds[1].z,
                            xy_lo: Point::new(component.bounds[0].x, component.bounds[0].y),
                            xy_hi: Point::new(component.bounds[1].x, component.bounds[1].y),
                        })
                        .collect(),
                })
            }
            _ => None,
        };
        let railing = match &element.shape {
            Shape::Railing { spec } => Some(RailingInfo {
                start: spec.start,
                end: spec.end,
                half_width: spec.post_width.max(spec.rail_width).max(0.0) * 0.5,
            }),
            _ => None,
        };
        let authored_bottom_offset = match &element.shape {
            Shape::Wall { .. } => Some(
                element
                    .wall_settings
                    .as_ref()
                    .map_or(0.0, |settings| settings.vertical_offsets().0),
            ),
            Shape::Column { bottom_offset, .. } => Some(*bottom_offset),
            // A ramp's authored offset may lift it above the story base, but a
            // negative offset sinks the ramp below the floor (negative rise):
            // that is a ground-piercing defect, never an allowance.
            Shape::Ramp { spec } => Some(spec.bottom_offset.max(0.0)),
            Shape::Stair { spec } => Some(spec.bottom_offset),
            Shape::CurtainWall { spec } => Some(spec.bottom_offset),
            _ => None,
        };
        let stair_soffit_drop = match &element.shape {
            Shape::Stair { spec } if spec.kind.is_straight() => {
                let run = spec.start.distance(spec.end);
                if run.is_finite() && run > 1e-12 {
                    spec.slab_thickness * run.hypot(spec.total_rise) / run
                } else {
                    0.0
                }
            }
            _ => 0.0,
        };
        records.push(Record {
            id: element.id,
            name: element.name.clone(),
            story: element.story,
            story_elevation,
            kind,
            lo,
            hi,
            footprint,
            wall,
            beam,
            ramp,
            slab,
            roof,
            curtain,
            railing,
            circulation_triangles,
            opening,
            scope: element.scope.clone(),
            excluded_from_gfa: element.is_excluded_from_gfa(),
            authored_bottom_offset,
            stair_soffit_drop,
        });
    }
    (records, audited)
}

/// Exact XY intersection of two simple polygons as disjoint convex fragments.
fn polygon_fragments(a: &[Point], b: &[Point]) -> Vec<Vec<Point>> {
    if a.len() < 3 || b.len() < 3 {
        return Vec::new();
    }
    let ta = geometry::triangulate_polygon(a);
    let tb = geometry::triangulate_polygon(b);
    let mut out = Vec::new();
    for tri_a in &ta {
        for tri_b in &tb {
            out.extend(geometry::intersect_footprint_with_polygon(tri_a, tri_b));
        }
    }
    out
}

fn fragments_area(fragments: &[Vec<Point>]) -> f64 {
    fragments
        .iter()
        .map(|fragment| geometry::polygon_area(fragment).abs())
        .sum()
}

fn fragments_centroid(fragments: &[Vec<Point>]) -> Option<Point> {
    let mut total = 0.0;
    let mut sx = 0.0;
    let mut sy = 0.0;
    for fragment in fragments {
        let area = geometry::polygon_area(fragment).abs();
        if area <= 0.0 || fragment.is_empty() {
            continue;
        }
        let n = fragment.len() as f64;
        let cx = fragment.iter().map(|p| p.x).sum::<f64>() / n;
        let cy = fragment.iter().map(|p| p.y).sum::<f64>() / n;
        total += area;
        sx += cx * area;
        sy += cy * area;
    }
    (total > 0.0).then(|| Point::new(sx / total, sy / total))
}

fn polygon_overlap_area(a: &[Point], b: &[Point]) -> f64 {
    fragments_area(&polygon_fragments(a, b))
}

fn geo_line_string(ring: &[Point]) -> geo::LineString<f64> {
    let mut coords: Vec<(f64, f64)> = ring.iter().map(|p| (p.x, p.y)).collect();
    if let (Some(&first), Some(&last)) = (coords.first(), coords.last())
        && (first.0 != last.0 || first.1 != last.1)
    {
        coords.push(first);
    }
    geo::LineString::from(coords)
}

fn geo_polygon_from_rings(rings: &[Vec<Point>]) -> Option<geo::Polygon<f64>> {
    use geo::Orient;
    let outer = rings.first()?;
    if outer.len() < 3 {
        return None;
    }
    let holes: Vec<geo::LineString<f64>> = rings[1..]
        .iter()
        .filter(|ring| ring.len() >= 3)
        .map(|ring| geo_line_string(ring))
        .collect();
    let poly = geo::Polygon::new(geo_line_string(outer), holes);
    Some(poly.orient(geo::orient::Direction::Default))
}

fn is_non_walkable_canopy_scope(scope: Option<&str>) -> bool {
    let Some(raw) = scope else {
        return false;
    };
    let normalized = raw.trim().to_ascii_lowercase();
    let head = normalized
        .split([':', '/', '.'])
        .next()
        .unwrap_or(normalized.as_str());
    matches!(
        head,
        "canopy" | "roof_canopy" | "non_walkable" | "site" | "eave" | "overhang"
    )
}

struct RawFinding {
    code: &'static str,
    severity: &'static str,
    element_ids: Vec<u64>,
    element_names: Vec<String>,
    story: u32,
    involved_stories: Vec<u32>,
    location_m: [f64; 3],
    measured_value: f64,
    threshold_or_expected: f64,
    message: String,
    fix_hint: String,
}

fn wall_direction(wall: &WallInfo) -> Point {
    let dx = wall.end.x - wall.start.x;
    let dy = wall.end.y - wall.start.y;
    let len = dx.hypot(dy);
    if len <= 1e-9 {
        Point::new(1.0, 0.0)
    } else {
        Point::new(dx / len, dy / len)
    }
}

/// Check 1: co-located duplicate or nested overlapping solids of the same kind.
fn check_overlapping_elements(records: &[Record]) -> Vec<RawFinding> {
    let candidates: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind.is_overlap_solid() && record.footprint.len() >= 3)
        .collect();
    let mut out = Vec::new();
    for i in 0..candidates.len() {
        for j in (i + 1)..candidates.len() {
            let a = candidates[i];
            let b = candidates[j];
            if a.kind != b.kind {
                continue;
            }
            let x_overlap = a.hi.x.min(b.hi.x) - a.lo.x.max(b.lo.x);
            let y_overlap = a.hi.y.min(b.hi.y) - a.lo.y.max(b.lo.y);
            let z_overlap = a.hi.z.min(b.hi.z) - a.lo.z.max(b.lo.z);
            if x_overlap <= BBOX_OVERLAP_EPS_M
                || y_overlap <= BBOX_OVERLAP_EPS_M
                || z_overlap <= BBOX_OVERLAP_EPS_M
            {
                continue;
            }
            if a.kind == Kind::Wall {
                let Some(wa) = &a.wall else { continue };
                let Some(wb) = &b.wall else { continue };
                let da = wall_direction(wa);
                let db = wall_direction(wb);
                // Legitimate L/T wall corners are perpendicular and never duplicates.
                if (da.x * db.x + da.y * db.y).abs() < 0.98 {
                    continue;
                }
            }
            let (smaller, _intersection, ratio, center) = if let (Some(ra), Some(rb)) =
                (region_of_slab_or_roof(a), region_of_slab_or_roof(b))
                && let (Some(pa), Some(pb)) = (
                    geo_polygon_from_rings(&ra.rings),
                    geo_polygon_from_rings(&rb.rings),
                ) {
                use geo::{Area, BooleanOps, Centroid};
                let smaller = pa.unsigned_area().min(pb.unsigned_area());
                if smaller <= 1e-6 {
                    continue;
                }
                let inter = pa.intersection(&pb);
                let intersection = inter.unsigned_area();
                let ratio = intersection / smaller;
                if ratio + 1e-9 < OVERLAP_RATIO_THRESHOLD {
                    continue;
                }
                let center = inter
                    .centroid()
                    .map(|c| Point::new(c.x(), c.y()))
                    .unwrap_or_else(|| a.center_xy());
                (smaller, intersection, ratio, center)
            } else {
                let smaller = a.footprint_area().min(b.footprint_area());
                if smaller <= 1e-6 {
                    continue;
                }
                let fragments = polygon_fragments(&a.footprint, &b.footprint);
                let intersection = fragments_area(&fragments);
                let ratio = intersection / smaller;
                if ratio + 1e-9 < OVERLAP_RATIO_THRESHOLD {
                    continue;
                }
                let center = fragments_centroid(&fragments).unwrap_or_else(|| a.center_xy());
                (smaller, intersection, ratio, center)
            };
            let z_mid = (a.lo.z.max(b.lo.z) + a.hi.z.min(b.hi.z)) * 0.5;
            let (first, second) = if a.id <= b.id { (a, b) } else { (b, a) };
            out.push(RawFinding {
                code: "OVERLAPPING_ELEMENTS",
                severity: "error",
                element_ids: vec![first.id, second.id],
                element_names: vec![first.name.clone(), second.name.clone()],
                story: first.story,
                involved_stories: vec![a.story, b.story],
                location_m: [round4(center.x), round4(center.y), round4(z_mid)],
                measured_value: round4(ratio),
                threshold_or_expected: OVERLAP_RATIO_THRESHOLD,
                fix_hint: format!(
                    "Remove the duplicate/nested {} or separate the pair until their XY overlap is below 50% of the {:.3} m² smaller footprint",
                    first.kind.label(),
                    smaller
                ),
                message: format!(
                    "{} {} '{}' and {} {} '{}' overlap {:.0}% of the smaller footprint (threshold 50%): co-located duplicate or nested solids",
                    a.kind.label(),
                    first.id,
                    first.name,
                    b.kind.label(),
                    second.id,
                    second.name,
                    ratio * 100.0
                ),
            });
        }
    }
    out
}

/// Vertical z range of a closed triangle solid at one XY point.
fn solid_z_range_at(triangles: &[[DVec3; 3]], point: Point) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for [a, b, c] in triangles {
        let denom = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
        if !denom.is_finite() || denom.abs() < 1e-12 {
            continue;
        }
        let l0 = ((b.y - c.y) * (point.x - c.x) + (c.x - b.x) * (point.y - c.y)) / denom;
        let l1 = ((c.y - a.y) * (point.x - c.x) + (a.x - c.x) * (point.y - c.y)) / denom;
        let l2 = 1.0 - l0 - l1;
        if l0 < -1e-6 || l1 < -1e-6 || l2 < -1e-6 {
            continue;
        }
        let z = l0 * a.z + l1 * b.z + l2 * c.z;
        lo = lo.min(z);
        hi = hi.max(z);
    }
    (lo <= hi).then_some((lo, hi))
}

fn sample_points(fragments: &[Vec<Point>]) -> Vec<Point> {
    let mut points = Vec::new();
    for fragment in fragments {
        if fragment.is_empty() {
            continue;
        }
        for &p in fragment {
            points.push(p);
        }
        for index in 0..fragment.len() {
            let a = fragment[index];
            let b = fragment[(index + 1) % fragment.len()];
            points.push(Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5));
        }
        let n = fragment.len() as f64;
        points.push(Point::new(
            fragment.iter().map(|p| p.x).sum::<f64>() / n,
            fragment.iter().map(|p| p.y).sum::<f64>() / n,
        ));
    }
    points
}

/// Check 2: Ramp/Stair solids cutting laterally through a Wall without a
/// covering opening. Side-by-side touching has zero intersection area and is
/// never reported.
fn check_circulation_wall_clash(records: &[Record]) -> Vec<RawFinding> {
    let walls: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Wall && record.wall.is_some())
        .collect();
    let circulations: Vec<&Record> = records
        .iter()
        .filter(|record| {
            matches!(record.kind, Kind::Ramp | Kind::Stair)
                && record.circulation_triangles.is_some()
                && record.footprint.len() >= 3
        })
        .collect();
    let mut out = Vec::new();
    for circulation in &circulations {
        let Some(triangles) = &circulation.circulation_triangles else {
            continue;
        };
        for wall in &walls {
            let Some(info) = &wall.wall else { continue };
            if wall.footprint.len() < 3 {
                continue;
            }
            if circulation.hi.x.min(wall.hi.x) - circulation.lo.x.max(wall.lo.x) <= 0.0
                || circulation.hi.y.min(wall.hi.y) - circulation.lo.y.max(wall.lo.y) <= 0.0
            {
                continue;
            }
            let fragments = polygon_fragments(&circulation.footprint, &wall.footprint);
            let area = fragments_area(&fragments);
            if area <= AREA_EPS_M2 {
                continue;
            }
            let direction = wall_direction(info);
            let left = Point::new(-direction.y, direction.x);
            let lateral = |p: Point| (p.x - info.start.x) * left.x + (p.y - info.start.y) * left.y;
            let mut in_lo = f64::INFINITY;
            let mut in_hi = f64::NEG_INFINITY;
            for fragment in &fragments {
                for &p in fragment {
                    let n = lateral(p);
                    in_lo = in_lo.min(n);
                    in_hi = in_hi.max(n);
                }
            }
            if !in_lo.is_finite() || !in_hi.is_finite() {
                continue;
            }
            let penetration = (in_hi - info.body_lo).min(info.body_hi - in_lo);
            if penetration <= CLASH_DEPTH_THRESHOLD_M {
                continue;
            }
            let samples = sample_points(&fragments);
            let mut z_lo = f64::INFINITY;
            let mut z_hi = f64::NEG_INFINITY;
            let mut local_ranges = Vec::with_capacity(samples.len());
            for &p in &samples {
                if let Some((a, b)) = solid_z_range_at(triangles, p) {
                    z_lo = z_lo.min(a);
                    z_hi = z_hi.max(b);
                    local_ranges.push((p, a, b));
                }
            }
            if local_ranges.is_empty() {
                z_lo = circulation.lo.z;
                z_hi = circulation.hi.z;
                for &p in &samples {
                    local_ranges.push((p, z_lo, z_hi));
                }
            }
            let z_overlap = z_hi.min(info.z_hi) - z_lo.max(info.z_lo);
            if z_overlap <= CLASH_Z_OVERLAP_THRESHOLD_M {
                continue;
            }
            // The crossing is allowed only when the wall's openings cover the
            // whole crossing region in XY and the full Z overlap band.
            let openings: Vec<&Record> = records
                .iter()
                .filter(|record| {
                    record.kind == Kind::Opening
                        && record
                            .opening
                            .as_ref()
                            .is_some_and(|opening| opening.host_wall == wall.id)
                })
                .collect();
            let cleared = !openings.is_empty()
                && local_ranges.iter().all(|&(p, a, b)| {
                    let band_lo = a.max(info.z_lo);
                    let band_hi = b.min(info.z_hi);
                    openings.iter().any(|opening| {
                        p.x >= opening.lo.x - 1e-6
                            && p.x <= opening.hi.x + 1e-6
                            && p.y >= opening.lo.y - 1e-6
                            && p.y <= opening.hi.y + 1e-6
                            && opening.lo.z <= band_lo + 1e-6
                            && opening.hi.z >= band_hi - 1e-6
                    })
                });
            if cleared {
                continue;
            }
            let center = fragments_centroid(&fragments).unwrap_or_else(|| circulation.center_xy());
            let z_mid = (z_lo.max(info.z_lo) + z_hi.min(info.z_hi)) * 0.5;
            out.push(RawFinding {
                code: "CIRCULATION_WALL_CLASH",
                severity: "error",
                element_ids: vec![circulation.id, wall.id],
                element_names: vec![circulation.name.clone(), wall.name.clone()],
                story: circulation.story,
                involved_stories: vec![circulation.story, wall.story],
                location_m: [round4(center.x), round4(center.y), round4(z_mid)],
                measured_value: round4(penetration),
                threshold_or_expected: CLASH_DEPTH_THRESHOLD_M,
                fix_hint: format!(
                    "Shift the {} clear of the wall by at least {:.3} m (leaving <= 0.050 m lateral penetration), or add a Door/Window opening covering the full crossing band",
                    circulation.kind.label(),
                    (penetration - CLASH_DEPTH_THRESHOLD_M).max(0.0)
                ),
                message: format!(
                    "{} {} '{}' cuts {:.3} m into Wall {} '{}' (threshold 0.05 m) with {:.3} m vertical overlap and no covering opening",
                    circulation.kind.label(),
                    circulation.id,
                    circulation.name,
                    penetration,
                    wall.id,
                    wall.name,
                    z_overlap
                ),
            });
        }
    }
    out
}

/// Check 3: Column bounding boxes intruding into a Door/Window opening void.
fn check_column_blocks_opening(records: &[Record]) -> Vec<RawFinding> {
    let columns: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Column)
        .collect();
    let openings: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Opening && record.opening.is_some())
        .collect();
    let mut out = Vec::new();
    for column in &columns {
        for opening in &openings {
            let Some(info) = &opening.opening else {
                continue;
            };
            let ox = column.hi.x.min(opening.hi.x) - column.lo.x.max(opening.lo.x);
            let oy = column.hi.y.min(opening.hi.y) - column.lo.y.max(opening.lo.y);
            let oz = column.hi.z.min(opening.hi.z) - column.lo.z.max(opening.lo.z);
            if ox <= OPENING_BLOCK_OVERLAP_M
                || oy <= OPENING_BLOCK_OVERLAP_M
                || oz <= OPENING_BLOCK_OVERLAP_M
            {
                continue;
            }
            let host = records.iter().find(|record| record.id == info.host_wall);
            let measured = ox.min(oy).min(oz);
            let location = [
                round4((column.lo.x.max(opening.lo.x) + column.hi.x.min(opening.hi.x)) * 0.5),
                round4((column.lo.y.max(opening.lo.y) + column.hi.y.min(opening.hi.y)) * 0.5),
                round4((column.lo.z.max(opening.lo.z) + column.hi.z.min(opening.hi.z)) * 0.5),
            ];
            let mut element_ids = vec![column.id, opening.id];
            let mut element_names = vec![column.name.clone(), opening.name.clone()];
            let mut involved = vec![column.story, opening.story];
            if let Some(host) = host {
                element_ids.push(host.id);
                element_names.push(host.name.clone());
                involved.push(host.story);
            }
            let host_text = host
                .map(|host| format!("Wall {} '{}'", host.id, host.name))
                .unwrap_or_else(|| format!("Wall {}", info.host_wall));
            out.push(RawFinding {
                code: "COLUMN_BLOCKS_OPENING",
                severity: "error",
                element_ids,
                element_names,
                story: column.story,
                involved_stories: involved,
                location_m: location,
                measured_value: round4(measured),
                threshold_or_expected: OPENING_BLOCK_OVERLAP_M,
                fix_hint: format!(
                    "Move Column {} at least {:.3} m clear of the opening void (current intrusion {:.3} m; limit 0.020 m) or relocate the opening",
                    column.id, measured, measured
                ),
                message: format!(
                    "Column {} '{}' intrudes {:.3} m into {} '{}' hosted by {} (threshold 0.02 m on XY and Z)",
                    column.id, column.name, measured, opening.kind.label(), opening.name, host_text
                ),
            });
        }
    }
    out
}

/// Check 4: derived z_min piercing the theoretical bottom elevation. Slab and
/// Beam extrude downward from top_offset and are deliberately excluded.
fn check_below_story_base(records: &[Record]) -> Vec<RawFinding> {
    let mut out = Vec::new();
    for record in records {
        if !record.kind.is_base_checked() {
            continue;
        }
        let authored = record.authored_bottom_offset.unwrap_or(0.0);
        let theoretical = record.story_elevation + authored - record.stair_soffit_drop;
        let z_min = record.lo.z;
        if z_min >= theoretical - BELOW_BASE_TOLERANCE_M {
            continue;
        }
        let penetration = theoretical - z_min;
        let center = record.center_xy();
        let soffit_note = if record.stair_soffit_drop > 0.0 {
            format!(", stair soffit drop {:.3} m", record.stair_soffit_drop)
        } else {
            String::new()
        };
        out.push(RawFinding {
            code: "BELOW_STORY_BASE",
            severity: "error",
            element_ids: vec![record.id],
            element_names: vec![record.name.clone()],
            story: record.story,
            involved_stories: vec![record.story],
            location_m: [round4(center.x), round4(center.y), round4(z_min)],
            measured_value: round4(penetration),
            threshold_or_expected: BELOW_BASE_TOLERANCE_M,
            fix_hint: format!(
                "Raise {} {} by at least {:.3} m (bottom z {:.3} m -> at least {:.3} m) or author a non-negative bottom offset",
                record.kind.label(),
                record.id,
                (penetration - BELOW_BASE_TOLERANCE_M).max(0.0),
                z_min,
                theoretical - BELOW_BASE_TOLERANCE_M
            ),
            message: format!(
                "{} {} '{}' bottom z={:.3} m pierces its story base z={:.3} m (authored bottom_offset {:.3} m{soffit_note}) by {:.3} m (> 0.02 m)",
                record.kind.label(),
                record.id,
                record.name,
                z_min,
                theoretical,
                authored,
                penetration
            ),
        });
    }
    out
}

/// Check 5: non-bottom-story Wall/Column/Ramp/Stair/CurtainWall with no
/// supporting solid within 0.05 m below and overlapping XY footprint.
fn check_floating_elements(records: &[Record], project: &Project) -> Vec<RawFinding> {
    let Some(min_elevation) = project
        .stories
        .iter()
        .map(|story| story.elevation)
        .filter(|value| value.is_finite())
        .min_by(f64::total_cmp)
    else {
        return Vec::new();
    };
    let supports: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind.is_support() && record.footprint.len() >= 3)
        .collect();
    let mut out = Vec::new();
    for record in records {
        if !matches!(
            record.kind,
            Kind::Wall | Kind::Column | Kind::Ramp | Kind::Stair | Kind::CurtainWall
        ) {
            continue;
        }
        let stair_base_z = (record.kind == Kind::Stair)
            .then(|| record.story_elevation + record.authored_bottom_offset.unwrap_or(0.0));
        if record.story_elevation <= min_elevation + FLOATING_VERTICAL_TOLERANCE_M
            || stair_base_z.is_some_and(|z| z <= min_elevation + FLOATING_VERTICAL_TOLERANCE_M)
        {
            continue;
        }
        let z_min = record.lo.z;
        let ref_z = stair_base_z.unwrap_or(z_min);
        let mut supported = false;
        let mut nearest_below: Option<f64> = None;
        for support in &supports {
            if support.id == record.id {
                continue;
            }
            let overlap = polygon_overlap_area(&record.footprint, &support.footprint);
            if overlap <= AREA_EPS_M2 {
                continue;
            }
            let meets_lo = support.hi.z >= z_min - FLOATING_VERTICAL_TOLERANCE_M
                && support.hi.z <= z_min + FLOATING_VERTICAL_TOLERANCE_M;
            let meets_stair_base = stair_base_z.is_some_and(|base_z| {
                support.hi.z >= base_z - FLOATING_VERTICAL_TOLERANCE_M
                    && support.hi.z <= base_z + FLOATING_VERTICAL_TOLERANCE_M
            });
            if (meets_lo || meets_stair_base) && support.lo.z < support.hi.z {
                supported = true;
                break;
            }
            if support.hi.z <= ref_z - FLOATING_VERTICAL_TOLERANCE_M {
                nearest_below =
                    Some(nearest_below.map_or(support.hi.z, |current| current.max(support.hi.z)));
            }
        }
        // A ribbon-window CurtainWall sits inside a host Wall's void at the
        // sill height. Nothing meets its bottom within 0.05 m from below (the
        // host wall solid's top is far above), yet the wall segment beneath the
        // void is the real support. Honour the opening whose bottom is level
        // with the curtain bottom when its host wall continues below it.
        if !supported && record.kind == Kind::CurtainWall {
            supported = records.iter().any(|opening| {
                opening.kind == Kind::Opening
                    && opening.opening.as_ref().is_some_and(|info| {
                        (opening.lo.z - z_min).abs() <= FLOATING_VERTICAL_TOLERANCE_M
                            && polygon_overlap_area(&record.footprint, &opening.footprint)
                                > AREA_EPS_M2
                            && records.iter().any(|host| {
                                host.id == info.host_wall
                                    && host.lo.z <= opening.lo.z + FLOATING_VERTICAL_TOLERANCE_M
                            })
                    })
            });
        }
        if supported {
            continue;
        }
        let gap = nearest_below.map_or(ref_z - min_elevation, |top| ref_z - top);
        let center = record.center_xy();
        out.push(RawFinding {
            code: "FLOATING_ELEMENT",
            severity: "warning",
            element_ids: vec![record.id],
            element_names: vec![record.name.clone()],
            story: record.story,
            involved_stories: vec![record.story],
            location_m: [round4(center.x), round4(center.y), round4(ref_z)],
            measured_value: round4(gap),
            threshold_or_expected: FLOATING_VERTICAL_TOLERANCE_M,
            fix_hint: format!(
                "Add a Slab/Beam/Wall/Column/Roof support under {} {} within 0.050 m below its bottom, or lower it by {:.3} m to meet the nearest support",
                record.kind.label(),
                record.id,
                gap
            ),
            message: format!(
                "{} {} '{}' bottom z={:.3} m on story {} has no supporting solid within 0.05 m below (hanging gap {:.3} m)",
                record.kind.label(),
                record.id,
                record.name,
                ref_z,
                record.story,
                gap
            ),
        });
    }
    out
}

/// Check 6: accidental micro wall fragments shorter than 0.15 m.
fn check_fragment_walls(records: &[Record]) -> Vec<RawFinding> {
    let mut out = Vec::new();
    for record in records {
        if record.kind != Kind::Wall {
            continue;
        }
        let Some(info) = &record.wall else { continue };
        if info.length >= FRAGMENT_WALL_LENGTH_M {
            continue;
        }
        let center = record.center_xy();
        let z_mid = (info.z_lo + info.z_hi) * 0.5;
        out.push(RawFinding {
            code: "FRAGMENT_WALL",
            severity: "warning",
            element_ids: vec![record.id],
            element_names: vec![record.name.clone()],
            story: record.story,
            involved_stories: vec![record.story],
            location_m: [round4(center.x), round4(center.y), round4(z_mid)],
            measured_value: round4(info.length),
            threshold_or_expected: FRAGMENT_WALL_LENGTH_M,
            fix_hint: format!(
                "Extend Wall {} by at least {:.3} m to reach a 0.150 m reference length (currently {:.3} m), or delete the fragment",
                record.id,
                (FRAGMENT_WALL_LENGTH_M - info.length).max(0.0),
                info.length
            ),
            message: format!(
                "Wall {} '{}' is only {:.3} m long (< 0.15 m): probable accidental fragment",
                record.id, record.name, info.length
            ),
        });
    }
    out
}

fn unit_direction(a: Point, b: Point) -> Point {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length = dx.hypot(dy);
    if length <= 1e-12 {
        Point::new(1.0, 0.0)
    } else {
        Point::new(dx / length, dy / length)
    }
}

fn point_at(a: Point, b: Point, t: f64) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn distance_point_to_polygon_boundary(point: Point, poly: &[Point]) -> f64 {
    if poly.len() < 2 {
        return f64::INFINITY;
    }
    (0..poly.len())
        .map(|i| geometry::segment_distance(point, poly[i], poly[(i + 1) % poly.len()]))
        .fold(f64::INFINITY, f64::min)
}

fn point_in_rings(point: Point, rings: &[Vec<Point>]) -> bool {
    let Some(outer) = rings.first() else {
        return false;
    };
    if !geometry::contains(point, outer) {
        return false;
    }
    !rings[1..]
        .iter()
        .any(|hole| geometry::contains(point, hole))
}

fn distance_point_to_rings(point: Point, rings: &[Vec<Point>]) -> f64 {
    if rings.is_empty() {
        return f64::INFINITY;
    }
    if point_in_rings(point, rings) {
        return 0.0;
    }
    rings
        .iter()
        .map(|ring| distance_point_to_polygon_boundary(point, ring))
        .fold(f64::INFINITY, f64::min)
}

fn nearest_point_on_polygon_boundary(point: Point, poly: &[Point]) -> (f64, Point) {
    let mut best = (f64::INFINITY, point);
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let t = (((point.x - a.x) * dx + (point.y - a.y) * dy) / (dx * dx + dy * dy).max(1e-18))
            .clamp(0.0, 1.0);
        let q = Point::new(a.x + dx * t, a.y + dy * t);
        let distance = point.distance(q);
        if distance < best.0 {
            best = (distance, q);
        }
    }
    best
}

fn polygon_distance(a: &[Point], b: &[Point]) -> f64 {
    if a.len() < 3 || b.len() < 3 {
        return f64::INFINITY;
    }
    if a.iter().any(|p| geometry::contains(*p, b)) || b.iter().any(|p| geometry::contains(*p, a)) {
        return 0.0;
    }
    let mut distance = f64::INFINITY;
    for i in 0..a.len() {
        let a0 = a[i];
        let a1 = a[(i + 1) % a.len()];
        for j in 0..b.len() {
            let b0 = b[j];
            let b1 = b[(j + 1) % b.len()];
            if geometry::segments_intersect(a0, a1, b0, b1) {
                return 0.0;
            }
            distance = distance
                .min(geometry::segment_distance(a0, b0, b1))
                .min(geometry::segment_distance(a1, b0, b1))
                .min(geometry::segment_distance(b0, a0, a1))
                .min(geometry::segment_distance(b1, a0, a1));
        }
    }
    distance
}

fn segment_intersection_t(a: Point, b: Point, c: Point, d: Point) -> Option<f64> {
    let rx = b.x - a.x;
    let ry = b.y - a.y;
    let sx = d.x - c.x;
    let sy = d.y - c.y;
    let denominator = rx * sy - ry * sx;
    if denominator.abs() <= 1e-12 {
        return None;
    }
    let qx = c.x - a.x;
    let qy = c.y - a.y;
    let t = (qx * sy - qy * sx) / denominator;
    let u = (qx * ry - qy * rx) / denominator;
    if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
        Some(t.clamp(0.0, 1.0))
    } else {
        None
    }
}

/// Parameter intervals (0..=1) of a segment that lie inside a simple polygon.
fn segment_polygon_intervals(a: Point, b: Point, poly: &[Point]) -> Vec<(f64, f64)> {
    if poly.len() < 3 {
        return Vec::new();
    }
    let mut cuts = vec![0.0, 1.0];
    for i in 0..poly.len() {
        if let Some(t) = segment_intersection_t(a, b, poly[i], poly[(i + 1) % poly.len()]) {
            cuts.push(t);
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|x, y| (*x - *y).abs() <= 1e-9);
    let mut intervals: Vec<(f64, f64)> = Vec::new();
    for pair in cuts.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        if hi - lo <= 1e-12 {
            continue;
        }
        let mid = point_at(a, b, (lo + hi) * 0.5);
        if !geometry::contains(mid, poly) || distance_point_to_polygon_boundary(mid, poly) <= 1e-5 {
            // Strictly interior only: a line grazing a polygon boundary is a
            // corner/skin coincidence, not a solid penetration.
            continue;
        }
        if let Some(last) = intervals.last_mut()
            && lo <= last.1 + 1e-9
        {
            last.1 = hi;
        } else {
            intervals.push((lo, hi));
        }
    }
    intervals
}

fn merged_axis_intervals(a: Point, b: Point, polygons: &[&[Point]]) -> Vec<(f64, f64)> {
    let mut all = Vec::new();
    for poly in polygons {
        all.extend(segment_polygon_intervals(a, b, poly));
    }
    all.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.total_cmp(&y.1)));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in all {
        if let Some(last) = merged.last_mut()
            && lo <= last.1 + 1e-9
        {
            last.1 = last.1.max(hi);
        } else {
            merged.push((lo, hi));
        }
    }
    merged
}

/// Very short protrusions at the two beam ends, with the XY location halfway
/// along the protruding segment. A beam end already inside the obstacle has 0.
fn beam_end_protrusions(a: Point, b: Point, intervals: &[(f64, f64)]) -> [Option<(f64, Point)>; 2] {
    if intervals.is_empty() {
        return [None, None];
    }
    let length = a.distance(b);
    let start = if intervals[0].0 <= 1e-9 {
        None
    } else {
        let distance = intervals[0].0 * length;
        Some((distance, point_at(a, b, intervals[0].0 * 0.5)))
    };
    let end = if intervals.last().is_some_and(|last| last.1 >= 1.0 - 1e-9) {
        None
    } else {
        let last = intervals.last().unwrap().1;
        let distance = (1.0 - last) * length;
        Some((distance, point_at(a, b, (last + 1.0) * 0.5)))
    };
    [start, end]
}

fn beam_z_range_at(beam: &BeamInfo, point: Point) -> Option<(f64, f64)> {
    if !beam.start_top.is_finite()
        || !beam.height.is_finite()
        || beam.height <= 0.0
        || !beam.slant_angle.is_finite()
    {
        return None;
    }
    if beam.arc.is_some() {
        return Some((beam.start_top - beam.height, beam.start_top));
    }
    let dx = beam.end.x - beam.start.x;
    let dy = beam.end.y - beam.start.y;
    let length = dx.hypot(dy);
    if length <= 1e-12 {
        return None;
    }
    let along = ((point.x - beam.start.x) * dx + (point.y - beam.start.y) * dy) / length;
    let angle = beam.slant_angle.to_radians();
    let top = beam.start_top + along * angle.tan();
    let bottom = top - beam.height / angle.cos();
    (top.is_finite() && bottom.is_finite()).then_some((bottom, top))
}

fn beam_protrusion_finding(
    beam: &Record,
    info: &BeamInfo,
    obstacle: &Record,
    obstacle_label: &str,
    polygons: &[&[Point]],
    probe: Point,
    obstacle_z: (f64, f64),
) -> Option<RawFinding> {
    let intervals = merged_axis_intervals(info.start, info.end, polygons);
    let ends = beam_end_protrusions(info.start, info.end, &intervals);
    let mut valid: Vec<(f64, Point)> = ends
        .into_iter()
        .flatten()
        .filter(|(distance, _)| {
            *distance >= BEAM_PROTRUSION_MIN_M - 1e-9 && *distance <= BEAM_PROTRUSION_MAX_M + 1e-9
        })
        .collect();
    if valid.is_empty() {
        return None;
    }
    valid.sort_by(|x, y| x.0.total_cmp(&y.0));
    let all_ends = valid
        .iter()
        .map(|(distance, _)| format!("{distance:.3} m"))
        .collect::<Vec<_>>()
        .join(" / ");
    let (protrusion, at) = valid.pop().unwrap();
    let local = beam_z_range_at(info, at).or_else(|| beam_z_range_at(info, probe));
    let z_mid = local.map_or((obstacle_z.0 + obstacle_z.1) * 0.5, |(lo, hi)| {
        (lo.max(obstacle_z.0) + hi.min(obstacle_z.1)) * 0.5
    });
    let hint = if valid.is_empty() {
        format!("Trim the beam end by {protrusion:.3} m back inside the {obstacle_label} face")
    } else {
        format!("Trim protruding beam ends by {all_ends} back inside the {obstacle_label} face")
    };
    Some(RawFinding {
        code: "BEAM_PROTRUDES_WALL",
        severity: "error",
        element_ids: vec![beam.id, obstacle.id],
        element_names: vec![beam.name.clone(), obstacle.name.clone()],
        story: beam.story,
        involved_stories: vec![beam.story, obstacle.story],
        location_m: [round4(at.x), round4(at.y), round4(z_mid)],
        measured_value: round4(protrusion),
        threshold_or_expected: BEAM_PROTRUSION_MIN_M,
        fix_hint: hint,
        message: format!(
            "Beam {} '{}' crosses {} {} '{}' and its end protrudes {:.3} m beyond the outer face along the beam axis (report range 0.020..=0.500 m; > 0.500 m is treated as an intentional cantilever)",
            beam.id, beam.name, obstacle_label, obstacle.id, obstacle.name, protrusion
        ),
    })
}

fn bbox_overlaps_xy(a: &Record, b: &Record, margin: f64) -> bool {
    a.hi.x + margin >= b.lo.x
        && b.hi.x + margin >= a.lo.x
        && a.hi.y + margin >= b.lo.y
        && b.hi.y + margin >= a.lo.y
}

/// Check 7: beams that either poke through an exterior wall/curtain wall by
/// 2–50 cm, or rise through the top of an overlapping slab/roof.
fn check_beam_protrudes_wall(records: &[Record]) -> Vec<RawFinding> {
    let beams: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Beam && record.beam.is_some())
        .collect();
    let walls: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Wall && record.wall.is_some())
        .collect();
    let curtains: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::CurtainWall && record.curtain.is_some())
        .collect();
    let mut out = Vec::new();
    for beam in &beams {
        let info = beam.beam.as_ref().unwrap();
        let beam_dir = unit_direction(info.start, info.end);
        for wall in &walls {
            let Some(wall_info) = &wall.wall else {
                continue;
            };
            if wall.footprint.len() < 3 || !bbox_overlaps_xy(beam, wall, 0.0) {
                continue;
            }
            let wall_dir = wall_direction(wall_info);
            if (beam_dir.x * wall_dir.x + beam_dir.y * wall_dir.y).abs() >= 0.98 {
                // Longitudinal beams are lintels/supports along the facade, not
                // transverse penetrations through its skin.
                continue;
            }
            let fragments = polygon_fragments(&beam.footprint, &wall.footprint);
            if fragments_area(&fragments) <= AREA_EPS_M2 {
                continue;
            }
            let probe = fragments_centroid(&fragments).unwrap_or_else(|| beam.center_xy());
            let Some((beam_lo, beam_hi)) = beam_z_range_at(info, probe) else {
                continue;
            };
            if beam_hi.min(wall_info.z_hi) - beam_lo.max(wall_info.z_lo) <= BEAM_WALL_Z_MIN_M {
                continue;
            }
            if let Some(finding) = beam_protrusion_finding(
                beam,
                info,
                wall,
                "Wall",
                &[wall.footprint.as_slice()],
                probe,
                (wall_info.z_lo, wall_info.z_hi),
            ) {
                out.push(finding);
            }
        }
        for curtain in &curtains {
            let Some(curtain_info) = &curtain.curtain else {
                continue;
            };
            if curtain_info.parts.is_empty() || !bbox_overlaps_xy(beam, curtain, 0.0) {
                continue;
            }
            let curtain_dir = unit_direction(curtain_info.start, curtain_info.end);
            if (beam_dir.x * curtain_dir.x + beam_dir.y * curtain_dir.y).abs() >= 0.98 {
                continue;
            }
            let mut hit_probe = None;
            for part in &curtain_info.parts {
                let fragments = polygon_fragments(&beam.footprint, &part.footprint);
                if fragments_area(&fragments) <= AREA_EPS_M2 {
                    continue;
                }
                let probe = fragments_centroid(&fragments).unwrap_or_else(|| beam.center_xy());
                let Some((beam_lo, beam_hi)) = beam_z_range_at(info, probe) else {
                    continue;
                };
                if beam_hi.min(part.z_hi) - beam_lo.max(part.z_lo) > BEAM_WALL_Z_MIN_M {
                    hit_probe = Some(probe);
                    break;
                }
            }
            let Some(probe) = hit_probe else {
                continue;
            };
            let polygons: Vec<&[Point]> = curtain_info
                .parts
                .iter()
                .map(|part| part.footprint.as_slice())
                .collect();
            if let Some(finding) = beam_protrusion_finding(
                beam,
                info,
                curtain,
                "Curtain Wall",
                &polygons,
                probe,
                (curtain.lo.z, curtain.hi.z),
            ) {
                out.push(finding);
            }
        }
    }

    for beam in &beams {
        for region_record in records.iter().filter(|record| {
            (record.kind == Kind::Slab && record.slab.is_some())
                || (record.kind == Kind::Roof && record.roof.is_some())
        }) {
            let region = if region_record.kind == Kind::Slab {
                region_record.slab.as_ref().unwrap()
            } else {
                region_record.roof.as_ref().unwrap()
            };
            if !bbox_overlaps_xy(beam, region_record, 0.0) {
                continue;
            }
            let fragments = polygon_fragments(&beam.footprint, &region_record.footprint);
            let mut overlap_area = fragments_area(&fragments);
            for hole in region.rings.iter().skip(1) {
                overlap_area -= fragments_area(&polygon_fragments(&beam.footprint, hole));
            }
            if overlap_area <= BEAM_SLAB_OVERLAP_MIN_M2 {
                continue;
            }
            let excess = beam.hi.z - region.top_z;
            if excess <= BEAM_WALL_Z_MIN_M {
                continue;
            }
            if region.top_z <= beam.lo.z + 1e-9 || region_record.lo.z >= beam.hi.z - 1e-9 {
                // A slab entirely below or entirely above the beam is not a
                // pierced upper/roof slab.
                continue;
            }
            let center = fragments_centroid(&fragments).unwrap_or_else(|| beam.center_xy());
            let kind_label = region_record.kind.label();
            out.push(RawFinding {
                code: "BEAM_PROTRUDES_WALL",
                severity: "error",
                element_ids: vec![beam.id, region_record.id],
                element_names: vec![beam.name.clone(), region_record.name.clone()],
                story: beam.story,
                involved_stories: vec![beam.story, region_record.story],
                location_m: [round4(center.x), round4(center.y), round4(region.top_z)],
                measured_value: round4(excess),
                threshold_or_expected: BEAM_WALL_Z_MIN_M,
                fix_hint: format!(
                    "Lower beam {} top by at least {:.3} m (to <= {:.3} m) or cut a clearance notch >= 0.020 m above the beam in the {}",
                    beam.id,
                    excess + BEAM_WALL_Z_MIN_M,
                    region.top_z - BEAM_WALL_Z_MIN_M,
                    kind_label.to_lowercase()
                ),
                message: format!(
                    "Beam {} '{}' top z={:.3} m rises {:.3} m above the top of {} {} '{}' (z={:.3} m) over a {:.3} m² XY overlap: beam pierces the slab/roof top",
                    beam.id,
                    beam.name,
                    beam.hi.z,
                    excess,
                    kind_label,
                    region_record.id,
                    region_record.name,
                    region.top_z,
                    overlap_area
                ),
            });
        }
    }
    out
}

/// Check 8: a column partly embedded in a wall footprint (5–90% of the column
/// area over a meaningful Z overlap). Face-touching and fully enclosed
/// construction columns are intentionally not reported.
fn check_column_embedded_in_wall(records: &[Record]) -> Vec<RawFinding> {
    let columns: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Column && record.footprint.len() >= 3)
        .collect();
    let walls: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Wall && record.wall.is_some())
        .collect();
    let openings: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Opening && record.opening.is_some())
        .collect();
    let mut out = Vec::new();
    for column in &columns {
        let area = column.footprint_area();
        if area <= 1e-6 {
            continue;
        }
        for wall in &walls {
            let Some(info) = &wall.wall else {
                continue;
            };
            if !bbox_overlaps_xy(column, wall, 0.0) {
                continue;
            }
            let z_overlap = column.hi.z.min(info.z_hi) - column.lo.z.max(info.z_lo);
            if z_overlap <= COLUMN_WALL_Z_MIN_M {
                continue;
            }
            // An opening through the wall means this wall is not a solid
            // embedding host at the column's location; COLUMN_BLOCKS_OPENING
            // already owns that defect and reporting an embedding ratio from
            // the gross wall footprint would double-count the same geometry.
            let sits_in_opening = openings.iter().any(|opening| {
                opening
                    .opening
                    .as_ref()
                    .is_some_and(|o| o.host_wall == wall.id)
                    && opening.hi.z.min(column.hi.z) - opening.lo.z.max(column.lo.z) > 0.02
                    && polygon_overlap_area(&opening.footprint, &column.footprint) > AREA_EPS_M2
            });
            if sits_in_opening {
                continue;
            }
            let fragments = polygon_fragments(&column.footprint, &wall.footprint);
            let overlap = fragments_area(&fragments);
            let ratio = overlap / area;
            if ratio < COLUMN_WALL_OVERLAP_MIN - 1e-9 || ratio > COLUMN_WALL_OVERLAP_MAX + 1e-9 {
                continue;
            }
            let center = fragments_centroid(&fragments).unwrap_or_else(|| column.center_xy());
            let z_mid = (column.lo.z.max(info.z_lo) + column.hi.z.min(info.z_hi)) * 0.5;
            out.push(RawFinding {
                code: "COLUMN_EMBEDDED_IN_WALL",
                severity: "warning",
                element_ids: vec![column.id, wall.id],
                element_names: vec![column.name.clone(), wall.name.clone()],
                story: column.story,
                involved_stories: vec![column.story, wall.story],
                location_m: [round4(center.x), round4(center.y), round4(z_mid)],
                measured_value: round4(ratio),
                threshold_or_expected: COLUMN_WALL_OVERLAP_MIN,
                fix_hint: format!(
                    "Shift Column {} clear of Wall {} (or fully enclose it in the wall): current overlap {:.0}% / {:.3} m² of a {:.3} m² footprint; target < 5% or > 90%",
                    column.id,
                    wall.id,
                    ratio * 100.0,
                    overlap,
                    area
                ),
                message: format!(
                    "Column {} '{}' is half-embedded in Wall {} '{}': {:.0}% of its {:.3} m² footprint overlaps the wall footprint over a {:.3} m Z overlap (report range 5%..=90%)",
                    column.id,
                    column.name,
                    wall.id,
                    wall.name,
                    ratio * 100.0,
                    area,
                    z_overlap
                ),
            });
        }
    }
    out
}

fn ramp_endpoints(info: &RampInfo) -> [(&'static str, Point, f64); 2] {
    [
        ("start", info.start, info.start_top),
        ("end", info.end, info.end_top),
    ]
}

/// Check 9: stepping at ramp-to-ramp or ramp-to-slab landings.
fn check_ramp_landing_steps(records: &[Record]) -> Vec<RawFinding> {
    let ramps: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Ramp && record.ramp.is_some())
        .collect();
    let slabs: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Slab && record.slab.is_some())
        .collect();
    let mut out = Vec::new();
    for i in 0..ramps.len() {
        for j in (i + 1)..ramps.len() {
            let a = ramps[i];
            let b = ramps[j];
            // Stacked ramps on another storey may share the same XY plan; they
            // are not a landing connection at one service level.
            if a.story != b.story {
                continue;
            }
            let a_info = a.ramp.as_ref().unwrap();
            let b_info = b.ramp.as_ref().unwrap();
            for (a_label, a_point, a_top) in ramp_endpoints(a_info) {
                for (b_label, b_point, b_top) in ramp_endpoints(b_info) {
                    let distance = a_point.distance(b_point);
                    if distance >= RAMP_ENDPOINT_NEAR_M {
                        continue;
                    }
                    let difference = (a_top - b_top).abs();
                    if difference <= RAMP_ENDPOINT_STEP_TOL_M {
                        continue;
                    }
                    let center =
                        Point::new((a_point.x + b_point.x) * 0.5, (a_point.y + b_point.y) * 0.5);
                    let (low_id, low_label, low_top, high_id, high_label, high_top) =
                        if a_top <= b_top {
                            (a.id, a_label, a_top, b.id, b_label, b_top)
                        } else {
                            (b.id, b_label, b_top, a.id, a_label, a_top)
                        };
                    out.push(RawFinding {
                        code: "RAMP_LANDING_STEP",
                        severity: "error",
                        element_ids: vec![a.id, b.id],
                        element_names: vec![a.name.clone(), b.name.clone()],
                        story: a.story,
                        involved_stories: vec![a.story, b.story],
                        location_m: [
                            round4(center.x),
                            round4(center.y),
                            round4((a_top + b_top) * 0.5),
                        ],
                        measured_value: round4(difference),
                        threshold_or_expected: RAMP_ENDPOINT_STEP_TOL_M,
                        fix_hint: format!(
                            "Adjust Ramp {low_id} {low_label} walking top from z={low_top:.3} m by at least {:.3} m to match Ramp {high_id} {high_label} top z={high_top:.3} m",
                            difference
                        ),
                        message: format!(
                            "Ramp {} '{}' {} end (top z={:.3} m) and Ramp {} '{}' {} end (top z={:.3} m) are {:.3} m apart in XY but differ {:.3} m in walking top elevation (limit 0.030 m)",
                            a.id, a.name, a_label, a_top, b.id, b.name, b_label, b_top, distance,
                            difference
                        ),
                    });
                }
            }
        }
    }

    for ramp in &ramps {
        let info = ramp.ramp.as_ref().unwrap();
        for (label, endpoint, top) in ramp_endpoints(info) {
            let mut best: Option<(f64, f64, &Record)> = None;
            for slab in &slabs {
                let slab_info = slab.slab.as_ref().unwrap();
                let difference = (top - slab_info.top_z).abs();
                if !(RAMP_SLAB_STEP_MIN_M..=RAMP_SLAB_STEP_MAX_M).contains(&difference) {
                    continue;
                }
                let distance = distance_point_to_rings(endpoint, &slab_info.rings);
                if !distance.is_finite() || distance >= RAMP_ENDPOINT_NEAR_M {
                    continue;
                }
                let better = best.is_none_or(|(best_distance, best_difference, _)| {
                    distance
                        .total_cmp(&best_distance)
                        .then_with(|| difference.total_cmp(&best_difference))
                        .is_lt()
                });
                if better {
                    best = Some((distance, difference, slab));
                }
            }
            let Some((distance, difference, slab)) = best else {
                continue;
            };
            let slab_info = slab.slab.as_ref().unwrap();
            // A ramp walking top above the slab reads "above" here and the
            // fix_hint lowers the ramp; only a top below the slab reads "below".
            let direction = if top > slab_info.top_z {
                "above"
            } else {
                "below"
            };
            let change = if top > slab_info.top_z {
                "Lower"
            } else {
                "Raise"
            };
            out.push(RawFinding {
                code: "RAMP_LANDING_STEP",
                severity: "error",
                element_ids: vec![ramp.id, slab.id],
                element_names: vec![ramp.name.clone(), slab.name.clone()],
                story: ramp.story,
                involved_stories: vec![ramp.story, slab.story],
                location_m: [round4(endpoint.x), round4(endpoint.y), round4(top)],
                measured_value: round4(difference),
                threshold_or_expected: RAMP_SLAB_STEP_MIN_M,
                fix_hint: format!(
                    "{change} Ramp {} {} walking top by {:.3} m to meet Slab {} top z={:.3} m (or add a matching landing transition)",
                    ramp.id, label, difference, slab.id, slab_info.top_z
                ),
                message: format!(
                    "Ramp {} '{}' {} endpoint at ({:.3}, {:.3}) is {:.3} m from Slab {} '{}' and its top z={:.3} m is {:.3} m {direction} the slab top z={:.3} m (landing-step range 0.050..=0.450 m)",
                    ramp.id,
                    ramp.name,
                    label,
                    endpoint.x,
                    endpoint.y,
                    distance,
                    slab.id,
                    slab.name,
                    top,
                    difference,
                    slab_info.top_z
                ),
            });
        }
    }
    out
}

fn wall_end_vertices(record: &Record, records: &[Record]) -> Vec<(Point, Point)> {
    let Some(info) = &record.wall else {
        return Vec::new();
    };
    let thickness = (info.body_hi - info.body_lo).abs();
    let limit = (thickness * 1.5).max(0.30);
    // Only free wall ends participate in an endpoint gap. A corner already
    // joined to its perpendicular guard/corridor wall (or seated on a column)
    // is an intentional support junction, even when another parallel wall
    // happens to pass 4 cm away along its flank.
    let attached = |endpoint: Point| {
        records.iter().any(|other| {
            other.id != record.id
                && matches!(other.kind, Kind::Wall | Kind::Column)
                && other.footprint.len() >= 3
                && geometry::contains(endpoint, &other.footprint)
        })
    };
    let start_free = !attached(info.start);
    let end_free = !attached(info.end);
    let mut points = Vec::new();
    for (free, endpoint, outward) in [
        (start_free, info.start, unit_direction(info.end, info.start)),
        (end_free, info.end, unit_direction(info.start, info.end)),
    ] {
        if !free {
            continue;
        }
        for point in &record.footprint {
            if point.distance(endpoint) <= limit {
                points.push((*point, outward));
            }
        }
    }
    points.sort_by(|a, b| {
        a.0.x
            .total_cmp(&b.0.x)
            .then_with(|| a.0.y.total_cmp(&b.0.y))
            .then_with(|| a.1.x.total_cmp(&b.1.x))
            .then_with(|| a.1.y.total_cmp(&b.1.y))
    });
    points.dedup_by(|a, b| a.0.distance(b.0) <= 1e-7 && a.1.distance(b.1) <= 1e-7);
    points
}

fn gap_is_bridged(
    records: &[Record],
    point: Point,
    first: u64,
    second: u64,
    z_lo: f64,
    z_hi: f64,
) -> bool {
    records.iter().any(|record| {
        if record.id == first
            || record.id == second
            || !matches!(record.kind, Kind::Opening | Kind::Wall | Kind::Column)
            || record.footprint.len() < 3
        {
            return false;
        }
        if record.hi.z.min(z_hi) - record.lo.z.max(z_lo) <= 0.02 {
            return false;
        }
        geometry::contains(point, &record.footprint)
            || distance_point_to_polygon_boundary(point, &record.footprint) <= 0.01
    })
}

/// Check 10: a real 5 mm–12 cm air gap between wall ends on the same storey,
/// using the actual joined wall solids (never centreline-only heuristics).
fn check_wall_endpoint_gap(records: &[Record]) -> Vec<RawFinding> {
    let walls: Vec<&Record> = records
        .iter()
        .filter(|record| {
            record.kind == Kind::Wall && record.wall.is_some() && record.footprint.len() >= 3
        })
        .collect();
    let mut out = Vec::new();
    for i in 0..walls.len() {
        for j in (i + 1)..walls.len() {
            let a = walls[i];
            let b = walls[j];
            if a.story != b.story {
                continue;
            }
            let Some(a_info) = &a.wall else { continue };
            let Some(b_info) = &b.wall else { continue };
            if a_info.z_hi.min(b_info.z_hi) - a_info.z_lo.max(b_info.z_lo) <= WALL_ENDPOINT_Z_MIN_M
            {
                continue;
            }
            if !bbox_overlaps_xy(a, b, WALL_GAP_MAX_M) {
                continue;
            }
            let overall = polygon_distance(&a.footprint, &b.footprint);
            if !overall.is_finite()
                || overall + 1e-9 < WALL_GAP_MIN_M
                || overall - 1e-9 > WALL_GAP_MAX_M
            {
                continue;
            }
            let mut best: Option<(f64, Point, Point)> = None;
            for (from, to) in [(a, b), (b, a)] {
                for (vertex, outward) in wall_end_vertices(from, records) {
                    if geometry::contains(vertex, &to.footprint) {
                        continue;
                    }
                    let (distance, nearest) =
                        nearest_point_on_polygon_boundary(vertex, &to.footprint);
                    if distance + 1e-9 < WALL_GAP_MIN_M || distance - 1e-9 > WALL_GAP_MAX_M {
                        continue;
                    }
                    // An endpoint gap is an extension-direction defect: the
                    // free end points toward the other wall and stops just
                    // short of it. A wall running parallel 4 cm beside another
                    // wall (as in a guard-wall reveal) is a different,
                    // legitimate side-by-side condition and is not an
                    // unclosed endpoint.
                    let gap_direction = unit_direction(vertex, nearest);
                    if gap_direction.x * outward.x + gap_direction.y * outward.y < 0.25 {
                        continue;
                    }
                    if best.is_none_or(|(current, _, _)| distance < current) {
                        best = Some((distance, vertex, nearest));
                    }
                }
            }
            let Some((gap, from, to)) = best else {
                continue;
            };
            let midpoint = Point::new((from.x + to.x) * 0.5, (from.y + to.y) * 0.5);
            let z_lo = a_info.z_lo.max(b_info.z_lo);
            let z_hi = a_info.z_hi.min(b_info.z_hi);
            if gap_is_bridged(records, midpoint, a.id, b.id, z_lo, z_hi) {
                continue;
            }
            let z_mid = (z_lo + z_hi) * 0.5;
            out.push(RawFinding {
                code: "WALL_ENDPOINT_GAP",
                severity: "warning",
                element_ids: vec![a.id, b.id],
                element_names: vec![a.name.clone(), b.name.clone()],
                story: a.story,
                involved_stories: vec![a.story, b.story],
                location_m: [round4(midpoint.x), round4(midpoint.y), round4(z_mid)],
                measured_value: round4(gap),
                threshold_or_expected: WALL_GAP_MIN_M,
                fix_hint: format!(
                    "Extend Wall {} or Wall {} by at least {:.3} m to close this {:.3} m micro-gap at the wall end (or leave an intentional opening > 0.120 m)",
                    a.id, b.id, gap, gap
                ),
                message: format!(
                    "Wall {} '{}' ends {:.3} m from Wall {} '{}' with only air in between (5 mm–12 cm micro-gap; no Opening, wall or column bridges the gap over a {:.3} m Z overlap)",
                    a.id,
                    a.name,
                    gap,
                    b.id,
                    b.name,
                    z_hi - z_lo
                ),
            });
        }
    }
    out
}

/// Check 11: a beam crossing a curtain wall in Z (the reference line is
/// substantially transverse to the beam). Beams touching the curtain head or
/// sill with <= 0.02 m overlap or running along its plane are not clashes.
fn check_curtain_beam_z_clash(records: &[Record]) -> Vec<RawFinding> {
    let curtains: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::CurtainWall && record.curtain.is_some())
        .collect();
    let beams: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == Kind::Beam && record.beam.is_some())
        .collect();
    let mut out = Vec::new();
    for curtain in &curtains {
        let Some(curtain_info) = &curtain.curtain else {
            continue;
        };
        if curtain_info.parts.is_empty() {
            continue;
        }
        let curtain_dir = unit_direction(curtain_info.start, curtain_info.end);
        for beam in &beams {
            let Some(beam_info) = &beam.beam else {
                continue;
            };
            if !bbox_overlaps_xy(beam, curtain, 0.0) {
                continue;
            }
            let overall_z = curtain.hi.z.min(beam.hi.z) - curtain.lo.z.max(beam.lo.z);
            if overall_z <= CURTAIN_BEAM_Z_MIN_M {
                continue;
            }
            let beam_dir = unit_direction(beam_info.start, beam_info.end);
            if (beam_dir.x * curtain_dir.x + beam_dir.y * curtain_dir.y).abs() >= 0.98 {
                // A beam running inside the curtain plane is a longitudinal
                // lintel/guide rail, not a transverse Z clash.
                continue;
            }
            let curtain_polygons: Vec<&[Point]> = curtain_info
                .parts
                .iter()
                .map(|part| part.footprint.as_slice())
                .collect();
            let axis_intervals =
                merged_axis_intervals(beam_info.start, beam_info.end, &curtain_polygons);
            let longest_axis_penetration = axis_intervals
                .iter()
                .map(|(lo, hi)| (hi - lo) * beam_info.start.distance(beam_info.end))
                .fold(0.0, f64::max);
            if longest_axis_penetration <= CURTAIN_BEAM_Z_MIN_M {
                // End-to-end perimeter corners only graze; a solid crossing
                // requires the beam axis to pass through >= 0.02 m of curtain
                // body, not merely meet its end at a corner.
                continue;
            }
            let mut best: Option<(f64, f64, Point)> = None;
            for part in &curtain_info.parts {
                if part.xy_lo.x > beam.hi.x
                    || part.xy_hi.x < beam.lo.x
                    || part.xy_lo.y > beam.hi.y
                    || part.xy_hi.y < beam.lo.y
                {
                    continue;
                }
                let fragments = polygon_fragments(&beam.footprint, &part.footprint);
                let area = fragments_area(&fragments);
                if area <= CURTAIN_BEAM_XY_MIN_M2 {
                    continue;
                }
                let probe = fragments_centroid(&fragments).unwrap_or_else(|| beam.center_xy());
                let Some((beam_lo, beam_hi)) = beam_z_range_at(beam_info, probe) else {
                    continue;
                };
                let z_overlap = beam_hi.min(part.z_hi) - beam_lo.max(part.z_lo);
                if z_overlap <= CURTAIN_BEAM_Z_MIN_M {
                    continue;
                }
                if best.is_none_or(|(current, _, _)| z_overlap > current) {
                    best = Some((z_overlap, area, probe));
                }
            }
            let Some((z_overlap, area, probe)) = best else {
                continue;
            };
            let z_mid = (curtain.lo.z.max(beam.lo.z) + curtain.hi.z.min(beam.hi.z)) * 0.5;
            out.push(RawFinding {
                code: "CURTAIN_BEAM_Z_CLASH",
                severity: "error",
                element_ids: vec![curtain.id, beam.id],
                element_names: vec![curtain.name.clone(), beam.name.clone()],
                story: curtain.story,
                involved_stories: vec![curtain.story, beam.story],
                location_m: [round4(probe.x), round4(probe.y), round4(z_mid)],
                measured_value: round4(z_overlap),
                threshold_or_expected: CURTAIN_BEAM_Z_MIN_M,
                fix_hint: format!(
                    "Move Beam {} clear of Curtain Wall {} by at least {:.3} m in Z (to <= 0.020 m overlap) or resize the curtain panel/frame around it",
                    beam.id,
                    curtain.id,
                    z_overlap + CURTAIN_BEAM_Z_MIN_M
                ),
                message: format!(
                    "Beam {} '{}' crosses Curtain Wall {} '{}' transversely with {:.3} m vertical overlap and {:.3} m² XY solid overlap (limit 0.020 m Z overlap); touching head/sill contact <= 0.02 m is allowed",
                    beam.id,
                    beam.name,
                    curtain.id,
                    curtain.name,
                    z_overlap,
                    area
                ),
            });
        }
    }
    out
}

fn protection_z_range(record: &Record) -> (f64, f64) {
    record
        .wall
        .as_ref()
        .map_or((record.lo.z, record.hi.z), |wall| (wall.z_lo, wall.z_hi))
}

fn distance_point_to_protector(point: Point, record: &Record) -> f64 {
    if let Some(railing) = &record.railing {
        return (geometry::segment_distance(point, railing.start, railing.end)
            - railing.half_width)
            .max(0.0);
    }
    if let Some(curtain) = &record.curtain {
        return curtain
            .parts
            .iter()
            .filter(|part| {
                point.x >= part.xy_lo.x - ROOF_EDGE_PROTECTION_RADIUS_M
                    && point.x <= part.xy_hi.x + ROOF_EDGE_PROTECTION_RADIUS_M
                    && point.y >= part.xy_lo.y - ROOF_EDGE_PROTECTION_RADIUS_M
                    && point.y <= part.xy_hi.y + ROOF_EDGE_PROTECTION_RADIUS_M
            })
            .map(|part| {
                if geometry::contains(point, &part.footprint) {
                    0.0
                } else {
                    distance_point_to_polygon_boundary(point, &part.footprint)
                }
            })
            .fold(f64::INFINITY, f64::min);
    }
    if record.footprint.len() < 3 {
        return f64::INFINITY;
    }
    if geometry::contains(point, &record.footprint) {
        0.0
    } else {
        distance_point_to_polygon_boundary(point, &record.footprint)
    }
}

fn region_of_slab_or_roof(record: &Record) -> Option<&PlanRegion> {
    match record.kind {
        Kind::Slab => record.slab.as_ref(),
        Kind::Roof => record.roof.as_ref(),
        _ => None,
    }
}

fn edge_covered_from_above(
    a: Point,
    b: Point,
    slab: &Record,
    slab_region: &PlanRegion,
    records: &[Record],
) -> bool {
    let length = a.distance(b);
    let samples = (length / 0.25).ceil().max(2.0) as usize;
    records.iter().any(|upper| {
        if upper.id == slab.id {
            return false;
        }
        let Some(region) = region_of_slab_or_roof(upper) else {
            return false;
        };
        if region.top_z <= slab_region.top_z + BEAM_WALL_Z_MIN_M {
            return false;
        }
        if region.area + 1e-4 < slab_region.area {
            return false;
        }
        (0..=samples).all(|sample| {
            point_in_rings(
                point_at(a, b, sample as f64 / samples as f64),
                &region.rings,
            )
        })
    })
}

/// Check 12: roof/terrace slab edges (outer perimeter and large courtyard
/// holes) left continuously open for more than 3 m without a guard.
fn check_roof_edge_unprotected(records: &[Record], min_elevation: f64) -> Vec<RawFinding> {
    let protectors: Vec<&Record> = records
        .iter()
        .filter(|record| {
            matches!(
                record.kind,
                Kind::Wall
                    | Kind::Railing
                    | Kind::CurtainWall
                    | Kind::Column
                    | Kind::Beam
                    | Kind::Stair
                    | Kind::ConceptMass
            )
        })
        .collect();
    let mut out = Vec::new();
    for slab in records {
        if slab.kind != Kind::Slab
            || slab.excluded_from_gfa
            || is_non_walkable_canopy_scope(slab.scope.as_deref())
        {
            continue;
        }
        let Some(slab_region) = &slab.slab else {
            continue;
        };
        if slab_region.top_z + 1e-9 < min_elevation + ROOF_EDGE_MIN_ELEVATION_ABOVE_BASE_M {
            continue;
        }
        let level_protectors: Vec<&Record> = protectors
            .iter()
            .copied()
            .filter(|protector| {
                let (lo, hi) = protection_z_range(protector);
                lo <= slab_region.top_z + ROOF_EDGE_PROTECTION_FOOT_TOL_M
                    && hi + 1e-9 >= slab_region.top_z + ROOF_EDGE_PROTECTION_HEIGHT_M
            })
            .collect();
        for (ring_index, ring) in slab_region.rings.iter().enumerate() {
            if ring.len() < 3 {
                continue;
            }
            if ring_index > 0
                && geometry::polygon_area(ring).abs() + 1e-9 < ROOF_EDGE_HOLE_MIN_AREA_M2
            {
                continue;
            }
            let ring_label = if ring_index == 0 { "outer" } else { "hole" };
            for edge_index in 0..ring.len() {
                let a = ring[edge_index];
                let b = ring[(edge_index + 1) % ring.len()];
                let length = a.distance(b);
                if length <= 1e-9 {
                    continue;
                }
                if edge_covered_from_above(a, b, slab, slab_region, records) {
                    continue;
                }
                let samples = (length / ROOF_EDGE_SAMPLE_STEP_M).ceil().max(2.0) as usize;
                let step = length / samples as f64;
                let mut covered = vec![false; samples + 1];
                for (index, value) in covered.iter_mut().enumerate() {
                    let point = point_at(a, b, index as f64 / samples as f64);
                    *value = level_protectors.iter().any(|protector| {
                        if point.x + ROOF_EDGE_PROTECTION_RADIUS_M < protector.lo.x
                            || point.x - ROOF_EDGE_PROTECTION_RADIUS_M > protector.hi.x
                            || point.y + ROOF_EDGE_PROTECTION_RADIUS_M < protector.lo.y
                            || point.y - ROOF_EDGE_PROTECTION_RADIUS_M > protector.hi.y
                        {
                            return false;
                        }
                        distance_point_to_protector(point, protector)
                            <= ROOF_EDGE_PROTECTION_RADIUS_M + 1e-9
                    });
                }
                let mut index = 0;
                while index <= samples {
                    if covered[index] {
                        index += 1;
                        continue;
                    }
                    let start = index;
                    while index <= samples && !covered[index] {
                        index += 1;
                    }
                    let end = index - 1;
                    let exposed = (end - start) as f64 * step;
                    if exposed <= ROOF_EDGE_MIN_EXPOSED_M + 1e-9 {
                        continue;
                    }
                    let midpoint = point_at(a, b, ((start + end) as f64 * 0.5) / samples as f64);
                    out.push(RawFinding {
                        code: "ROOF_EDGE_UNPROTECTED",
                        severity: "warning",
                        element_ids: vec![slab.id],
                        element_names: vec![slab.name.clone()],
                        story: slab.story,
                        involved_stories: vec![slab.story],
                        location_m: [
                            round4(midpoint.x),
                            round4(midpoint.y),
                            round4(slab_region.top_z),
                        ],
                        measured_value: round4(exposed),
                        threshold_or_expected: ROOF_EDGE_MIN_EXPOSED_M,
                        fix_hint: format!(
                            "Add a Wall/Railing/CurtainWall (or other vertical solid) at least {:.3} m high above slab top z={:.3} m within {:.3} m of this {:.3} m exposed {} edge, or break the run with guards to <= 3.000 m (stair/ramp gaps up to 1.600 m are acceptable)",
                            ROOF_EDGE_PROTECTION_HEIGHT_M,
                            slab_region.top_z,
                            ROOF_EDGE_PROTECTION_RADIUS_M,
                            exposed,
                            ring_label
                        ),
                        message: format!(
                            "Slab {} '{}' {} edge is continuously unprotected for {:.3} m (limit 3.000 m): no Wall/Railing/CurtainWall/vertical solid rises >= 0.600 m above slab top z={:.3} m within 0.400 m along the edge",
                            slab.id,
                            slab.name,
                            ring_label,
                            exposed,
                            slab_region.top_z
                        ),
                    });
                }
            }
        }
    }
    out
}

fn severity_rank(severity: &str) -> u8 {
    if severity == "error" { 0 } else { 1 }
}

/// Audit one project snapshot. Pure: only reads the project.
pub fn audit(project: &Project, request: &Request) -> Result<Value, AuditError> {
    let max_findings = request.max_findings.unwrap_or(DEFAULT_MAX_FINDINGS);
    if !(MIN_FINDINGS..=MAX_FINDINGS).contains(&max_findings) {
        return Err(AuditError::invalid(format!(
            "max_findings must be in {MIN_FINDINGS}..={MAX_FINDINGS}"
        )));
    }
    if let Some(story) = request.story
        && !project
            .stories
            .iter()
            .any(|candidate| candidate.id == story)
    {
        return Err(AuditError::invalid(format!("story {story} does not exist")));
    }
    let (records, audited_elements) = build_records(project);
    let mut findings = Vec::new();
    findings.extend(check_overlapping_elements(&records));
    findings.extend(check_circulation_wall_clash(&records));
    findings.extend(check_column_blocks_opening(&records));
    findings.extend(check_below_story_base(&records));
    findings.extend(check_floating_elements(&records, project));
    findings.extend(check_fragment_walls(&records));
    if !matches!(request.profile, Some(AuditProfile::Core)) {
        findings.extend(check_beam_protrudes_wall(&records));
        findings.extend(check_column_embedded_in_wall(&records));
        findings.extend(check_ramp_landing_steps(&records));
        findings.extend(check_wall_endpoint_gap(&records));
        findings.extend(check_curtain_beam_z_clash(&records));
        if let Some(min_elevation) = project
            .stories
            .iter()
            .map(|story| story.elevation)
            .filter(|value| value.is_finite())
            .min_by(f64::total_cmp)
        {
            findings.extend(check_roof_edge_unprotected(&records, min_elevation));
        }
    }
    if let Some(story) = request.story {
        findings.retain(|finding| finding.involved_stories.contains(&story));
    }
    findings.sort_by(|a, b| {
        severity_rank(a.severity)
            .cmp(&severity_rank(b.severity))
            .then_with(|| a.code.cmp(b.code))
            .then_with(|| a.element_ids.cmp(&b.element_ids))
            .then_with(|| {
                a.location_m
                    .iter()
                    .zip(b.location_m.iter())
                    .map(|(x, y)| x.total_cmp(y))
                    .find(|order| *order != Ordering::Equal)
                    .unwrap_or(Ordering::Equal)
            })
            .then_with(|| a.message.cmp(&b.message))
    });
    let error_count = findings
        .iter()
        .filter(|finding| finding.severity == "error")
        .count();
    let warning_count = findings.len() - error_count;
    let mut by_code = BTreeMap::<String, usize>::new();
    for finding in &findings {
        *by_code.entry(finding.code.to_string()).or_insert(0) += 1;
    }
    let truncated = findings.len() > max_findings;
    if truncated {
        findings.truncate(max_findings);
    }
    let status = if error_count == 0 && warning_count == 0 {
        "ok"
    } else {
        "issues_found"
    };
    let findings: Vec<Value> = findings
        .into_iter()
        .map(|finding| {
            json!({
                "code": finding.code,
                "severity": finding.severity,
                "element_ids": finding.element_ids,
                "element_names": finding.element_names,
                "story": finding.story,
                "location_m": finding.location_m,
                "measured_value": finding.measured_value,
                "threshold_or_expected": finding.threshold_or_expected,
                "message": finding.message,
                "fix_hint": finding.fix_hint,
            })
        })
        .collect();
    Ok(json!({
        "status": status,
        "revision": request.expected_revision,
        "audited_elements": audited_elements,
        "summary": {
            "error_count": error_count,
            "warning_count": warning_count,
            "by_code": by_code,
        },
        "findings": findings,
        "truncated": truncated,
    }))
}

/// Independent discovery payload, available through describe_command without
/// adding the request schema to the aggregate get_native_schema response.
pub fn description(name: &str) -> Option<Value> {
    if name != "audit_model_geometry" {
        return None;
    }
    let schema = serde_json::to_value(schemars::schema_for!(Request)).ok()?;
    Some(json!({
        "name": "audit_model_geometry",
        "version": 1,
        "native_type": false,
        "method": "audit_model_geometry",
        "read_only": true,
        "requires_write_authorization": false,
        "requires_receipt": false,
        "input_schema": schema,
        "parameters_schema": schema,
        "units": {"model_length": "m", "measured_value": "m for clash/penetration/length/gap, ratio for overlap", "location_m": "project metres [x,y,z]"},
        "semantics": "Pure read-only deterministic BIM geometry audit over the authoritative derived geometry. Optional profile=standard (default when omitted) runs all twelve checks; profile=core runs only the original six: OVERLAPPING_ELEMENTS (error: same-kind Wall/Column/Slab/Ramp/Stair/Beam/Roof pair with 3D bbox overlap and XY footprint intersection >= 50% of the smaller footprint, subtracting authored Slab/Roof holes via polygon boolean intersection; e.g. a square column enclosing a round column or duplicated co-located solids; legitimate host wall openings and L/T wall corners are excluded); CIRCULATION_WALL_CLASH (error: Ramp/Stair solid penetrating a Wall laterally by more than 0.05 m with more than 0.10 m vertical overlap where the crossing is not fully covered by a Door/Window opening on that wall; side-by-side touching is allowed); COLUMN_BLOCKS_OPENING (error: Column 3D bounding box overlapping a Door/Window opening void by more than 0.02 m on X, Y and Z); BELOW_STORY_BASE (error: derived z_min below story_elevation + authored bottom_offset - 0.02 m for Ramp/Wall/Column/CurtainWall and below story_elevation + bottom_offset - stair_soffit_drop - 0.02 m for Stair; a negative ramp bottom_offset is a ground-piercing defect and is not an allowance, while a Stair's negative bottom_offset supports suspended/split-level flights; normal Stair sloped soffit drop and normal Slab/Beam downward extrusion are excluded); FLOATING_ELEMENT (warning: non-bottom-story Wall/Column/Ramp/Stair/CurtainWall with no Slab/Beam/Wall/Column/Roof/Ramp/ConceptMass support top within 0.05 m below and overlapping XY footprint; for Stair, support top within 0.05 m of either derived lo.z or start datum story_elevation + bottom_offset satisfies support); FRAGMENT_WALL (warning: straight or arc wall reference length below 0.15 m). Architectural Standard-only checks: BEAM_PROTRUDES_WALL (error: a transverse Beam crossing a Wall or CurtainWall with XY footprint intersection and > 0.02 m local Z overlap whose end protrudes 0.020..=0.500 m beyond the outer face along the beam axis; > 0.500 m is treated as an intentional cantilever and a beam end stopping inside/at the wall centreline is ignored; also an error when beam.hi.z is > 0.02 m above the top of an overlapping upper/roof Slab or Roof with > 0.02 m² XY overlap and Z overlap, i.e. the beam pierces the slab/roof top); COLUMN_EMBEDDED_IN_WALL (warning: Column/Wall Z overlap > 0.10 m and exact footprint intersection / column footprint area in 0.05..=0.90; < 0.05 face-touching and > 0.90 fully enclosed construction columns are excluded, as is a column occupying a hosted opening void); RAMP_LANDING_STEP (error: same-storey Ramp endpoints within 0.25 m XY whose walking top elevations differ by > 0.03 m, or a Ramp endpoint within 0.25 m of a Slab footprint whose top differs by 0.05..=0.45 m, excluding cross-storey long ramps far above/below a slab); WALL_ENDPOINT_GAP (warning: same-storey Wall solids with a real 0.005..=0.12 m air gap between an end vertex and the other joined wall, Z overlap > 0.10 m, and no Opening or third Wall/Column bridging the gap; joined L/T solids touch at zero gap and are excluded); CURTAIN_BEAM_Z_CLASH (error: a transverse CurtainWall/Beam pair with > 0.02 m² XY solid overlap and > 0.02 m Z overlap; exact head/sill contact <= 0.02 m and beams running along the curtain plane are excluded); ROOF_EDGE_UNPROTECTED (warning: a Slab whose top z >= lowest story elevation + 2.0 m, with no equal/larger upper Slab or Roof covering the edge, has an outer-contour or area >= 4.0 m² hole edge continuously exposed for > 3.0 m without a Wall/Railing/CurtainWall or vertically adjacent solid whose foot is <= slab top + 0.10 m, top >= slab top + 0.60 m and horizontal distance <= 0.40 m; sloped Shape::Roof and Slabs marked with non-walkable Element.scope canopy/roof_canopy/non_walkable/site/eave/overhang are exempt). Every finding carries a deterministic non-empty fix_hint with a quantitative repair suggestion. Optional story filters findings belonging to or spanning that story; optional max_findings is 1..=200 (default 100) and truncation sets truncated=true while summary counts all filtered findings. Findings are sorted deterministically by severity, code and element_ids. Added optional highlight_findings=true selects the unique returned finding element_ids with the existing host selection (next host poll, get_context.selection/context_revision reflect the volatile selection). No write authorization, receipt, model write, revision change, undo/history change or recovery write occurs; without highlight_findings=true the selection is unchanged too; the audit never focuses a window.",
        "checks": {
            "OVERLAPPING_ELEMENTS": "error, ratio >= 0.50 (Slab/Roof subtract authored holes)",
            "CIRCULATION_WALL_CLASH": "error, penetration > 0.05 m and Z overlap > 0.10 m without covering opening",
            "COLUMN_BLOCKS_OPENING": "error, XY and Z overlap > 0.02 m",
            "BELOW_STORY_BASE": "error, z_min < story_elevation + bottom_offset - stair_soffit_drop - 0.02 m",
            "FLOATING_ELEMENT": "warning, no support within 0.05 m below on non-bottom stories (Stair checks lo.z or start datum)",
            "FRAGMENT_WALL": "warning, wall length < 0.15 m",
            "BEAM_PROTRUDES_WALL": "error, transverse beam protrudes 0.020..=0.500 m past wall/curtain face, or beam top > 0.02 m above an overlapping upper Slab/Roof top (XY overlap > 0.02 m²)",
            "COLUMN_EMBEDDED_IN_WALL": "warning, Column/Wall Z overlap > 0.10 m and footprint overlap ratio 0.05..=0.90",
            "RAMP_LANDING_STEP": "error, ramp endpoint XY < 0.25 m with > 0.03 m ramp-ramp top step, or 0.05..=0.45 m ramp-slab top step",
            "WALL_ENDPOINT_GAP": "warning, same-storey joined wall gap 0.005..=0.12 m with Z overlap > 0.10 m and no opening/wall/column bridging",
            "CURTAIN_BEAM_Z_CLASH": "error, transverse curtain/beam XY solid overlap > 0.02 m² and Z overlap > 0.02 m",
            "ROOF_EDGE_UNPROTECTED": "warning, roof/terrace slab edge (> 3.0 m continuous run, slab top >= base + 2.0 m) with no >= 0.60 m guard within 0.40 m (exempt: canopy/roof_canopy/non_walkable/site/eave/overhang scope)"
        },
        "errors": ["TARGET_MISMATCH", "REVISION_CONFLICT", "INVALID_AUDIT_REQUEST", "AUDIT_BUSY"]
    }))
}

/// Independent discovery payload for the read-only audit highlight helper.
pub fn highlight_description(name: &str) -> Option<Value> {
    if name != "highlight_elements" {
        return None;
    }
    let schema = serde_json::to_value(schemars::schema_for!(HighlightRequest)).ok()?;
    Some(json!({
        "name": "highlight_elements",
        "version": 1,
        "native_type": false,
        "method": "highlight_elements",
        "read_only": true,
        "requires_write_authorization": false,
        "requires_receipt": false,
        "input_schema": schema,
        "parameters_schema": schema,
        "units": {"element_ids": "existing model element ids"},
        "semantics": "Read-only selection helper in the spirit of Tapir highlight_failures: pass 1..=256 unique existing element ids (for example the flattened element_ids of audit_model_geometry findings) and the host calls the same Editor::set_selection used by the desktop pointer/marquee selection. No write authorization, receipt, model mutation, revision/dirty/undo/history change or recovery write occurs; selection is volatile application state only (get_context.selection and context_revision reflect it). audit_model_geometry with highlight_findings=true applies the same mechanism automatically to the returned findings on the next host poll. Unknown ids return INVALID_HIGHLIGHT_REQUEST without changing the selection.",
        "errors": ["TARGET_MISMATCH", "REVISION_CONFLICT", "INVALID_HIGHLIGHT_REQUEST"]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Material, Project};

    fn request(revision: u64) -> Request {
        Request {
            target: crate::automation::Target {
                instance_id: "test".into(),
                project_id: "a".repeat(64),
                document_session_id: 1,
            },
            expected_revision: revision,
            story: None,
            max_findings: None,
            highlight_findings: false,
            profile: None,
        }
    }

    #[test]
    fn empty_project_is_clean_and_request_bounds_are_validated() {
        let project = Project::default();
        let report = audit(&project, &request(0)).unwrap();
        assert_eq!(report["status"], "ok");
        assert_eq!(report["summary"]["error_count"], 0);
        assert_eq!(report["summary"]["warning_count"], 0);
        assert_eq!(report["findings"].as_array().unwrap().len(), 0);
        let mut bad = request(0);
        bad.max_findings = Some(0);
        assert_eq!(
            audit(&project, &bad).unwrap_err().code,
            "INVALID_AUDIT_REQUEST"
        );
        let mut bad = request(0);
        bad.story = Some(9);
        assert_eq!(
            audit(&project, &bad).unwrap_err().code,
            "INVALID_AUDIT_REQUEST"
        );
    }

    #[test]
    fn stair_soffit_drop_is_allowed_but_deeper_penetration_is_reported() {
        let mut project = Project::default();
        let spec = crate::stairs::StairSpec {
            start: Point::new(0.0, 0.0),
            end: Point::new(4.8, 0.0),
            width: 1.1,
            total_rise: 3.2,
            risers: 18,
            slab_thickness: 0.10,
            handrail_height: 1.0,
            kind: crate::stairs::StairKind::Straight,
            bottom_offset: 0.0,
        };
        project.add(0, Material::Concrete, Shape::Stair { spec: spec.clone() });
        let run = spec.start.distance(spec.end);
        let expected = spec.slab_thickness * run.hypot(spec.total_rise) / run;
        let (mut records, audited) = build_records(&project);
        assert_eq!(audited, 1);
        assert_eq!(records.len(), 1);
        assert!((records[0].stair_soffit_drop - expected).abs() < 1e-12);
        assert!(
            check_below_story_base(&records).is_empty(),
            "normal sloped stair soffit must be allowed"
        );
        assert_eq!(audit(&project, &request(0)).unwrap()["status"], "ok");

        // Lower only the derived envelope below the theoretical soffit: the
        // still-live penetration check must report the abnormal drop.
        records[0].lo.z -= 0.08;
        let findings = check_below_story_base(&records);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, "BELOW_STORY_BASE");
        assert!(findings[0].message.contains("stair soffit drop"));
        assert!(
            findings[0].measured_value > 0.02,
            "measured penetration must exceed tolerance"
        );
    }
}

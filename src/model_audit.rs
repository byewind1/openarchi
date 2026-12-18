//! Pure read-only BIM geometry audit for Agents: deterministic architectural
//! QA findings computed from the project's authoritative derived geometry.
//! No model write, revision change, selection change, undo/history change,
//! recovery write or window focus occurs. The command is discovered through
//! `describe_command`, never added to the aggregate `get_native_schema`.
use crate::derivation_cache::DerivationCache;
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
    circulation_triangles: Option<Vec<[DVec3; 3]>>,
    opening: Option<OpeningInfo>,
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
            Shape::Stair { .. } => Some(0.0),
            Shape::CurtainWall { spec } => Some(spec.bottom_offset),
            _ => None,
        };
        let stair_soffit_drop = match &element.shape {
            Shape::Stair { spec } => {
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
            circulation_triangles,
            opening,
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
        if record.story_elevation <= min_elevation + FLOATING_VERTICAL_TOLERANCE_M {
            continue;
        }
        let z_min = record.lo.z;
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
            if support.hi.z >= z_min - FLOATING_VERTICAL_TOLERANCE_M
                && support.hi.z <= z_min + FLOATING_VERTICAL_TOLERANCE_M
                && support.lo.z < support.hi.z
            {
                supported = true;
                break;
            }
            if support.hi.z <= z_min - FLOATING_VERTICAL_TOLERANCE_M {
                nearest_below =
                    Some(nearest_below.map_or(support.hi.z, |current| current.max(support.hi.z)));
            }
        }
        if supported {
            continue;
        }
        let gap = nearest_below.map_or(z_min - min_elevation, |top| z_min - top);
        let center = record.center_xy();
        out.push(RawFinding {
            code: "FLOATING_ELEMENT",
            severity: "warning",
            element_ids: vec![record.id],
            element_names: vec![record.name.clone()],
            story: record.story,
            involved_stories: vec![record.story],
            location_m: [round4(center.x), round4(center.y), round4(z_min)],
            measured_value: round4(gap),
            threshold_or_expected: FLOATING_VERTICAL_TOLERANCE_M,
            message: format!(
                "{} {} '{}' bottom z={:.3} m on story {} has no supporting solid within 0.05 m below (hanging gap {:.3} m)",
                record.kind.label(),
                record.id,
                record.name,
                z_min,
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
            message: format!(
                "Wall {} '{}' is only {:.3} m long (< 0.15 m): probable accidental fragment",
                record.id, record.name, info.length
            ),
        });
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
        "semantics": "Pure read-only deterministic BIM geometry audit over the authoritative derived geometry. Six checks: OVERLAPPING_ELEMENTS (error: same-kind Wall/Column/Slab/Ramp/Stair/Beam/Roof pair with 3D bbox overlap and XY footprint intersection >= 50% of the smaller footprint, e.g. a square column enclosing a round column or duplicated co-located solids; legitimate host wall openings and L/T wall corners are excluded); CIRCULATION_WALL_CLASH (error: Ramp/Stair solid penetrating a Wall laterally by more than 0.05 m with more than 0.10 m vertical overlap where the crossing is not fully covered by a Door/Window opening on that wall; side-by-side touching is allowed); COLUMN_BLOCKS_OPENING (error: Column 3D bounding box overlapping a Door/Window opening void by more than 0.02 m on X, Y and Z); BELOW_STORY_BASE (error: derived z_min below story_elevation + authored bottom_offset - 0.02 m for Ramp/Wall/Column/CurtainWall and below story_elevation - slab_thickness * hypot(run,total_rise) / run - 0.02 m for Stair; a negative ramp bottom_offset is a ground-piercing defect and is not an allowance, normal Stair sloped soffit drop and normal Slab/Beam downward extrusion are excluded); FLOATING_ELEMENT (warning: non-bottom-story Wall/Column/Ramp/Stair/CurtainWall with no Slab/Beam/Wall/Column/Roof/Ramp/ConceptMass support top within 0.05 m below and overlapping XY footprint); FRAGMENT_WALL (warning: straight or arc wall reference length below 0.15 m). Optional story filters findings belonging to or spanning that story; optional max_findings is 1..=200 (default 100) and truncation sets truncated=true while summary counts all filtered findings. Findings are sorted deterministically by severity, code and element_ids. Added optional highlight_findings=true selects the unique returned finding element_ids with the existing host selection (next host poll, get_context.selection/context_revision reflect the volatile selection). No write authorization, receipt, model write, revision change, undo/history change or recovery write occurs; without highlight_findings=true the selection is unchanged too; the audit never focuses a window.",
        "checks": {
            "OVERLAPPING_ELEMENTS": "error, ratio >= 0.50",
            "CIRCULATION_WALL_CLASH": "error, penetration > 0.05 m and Z overlap > 0.10 m without covering opening",
            "COLUMN_BLOCKS_OPENING": "error, XY and Z overlap > 0.02 m",
            "BELOW_STORY_BASE": "error, z_min < story_elevation + bottom_offset - stair_soffit_drop - 0.02 m",
            "FLOATING_ELEMENT": "warning, no support within 0.05 m below on non-bottom stories",
            "FRAGMENT_WALL": "warning, wall length < 0.15 m"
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

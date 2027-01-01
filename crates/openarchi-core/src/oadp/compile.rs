//! `oa_compile_zones_to_bim`: reversible, non-destructive compiler from closed
//! orthogonal straight-edge `Zone` elements to exterior/interior walls, windows
//! (by orientation WWR with corner clearance), doors (from `ProgramGraph`
//! `flow`/`adjacent` relations), and optional slabs.
//!
//! Deliberately rejects diagonal, curved, or holed zones with structured
//! `SteeringError` instead of silently flattening or guessing geometry.

use crate::governance::{
    LockKind, LockOwner, LockTarget, check_branch_promote_locks, element_xy_bbox,
};
use crate::layers::{ARCHICAD_LAYER, ElementLayer};
use crate::model::{
    CompiledFrom, Element, Material, OpeningKind, Point, Project, Shape, SlabContour, WallContour,
};
use crate::oadp::{
    SteeringError, project_north_angle_deg, true_azimuth_deg, validate_idempotency_key,
};
use crate::program::RelationKind;
use crate::view_settings::RenovationStatus;
use crate::wall::WallSettings;
use crate::wall_join2d;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const EPS: f64 = 1e-4;
const SNAP_M: f64 = 1e-3;
const MIN_SEG_M: f64 = 0.05;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FacadeWwrByOrientation {
    #[serde(default)]
    pub north: Option<f64>,
    #[serde(default)]
    pub south: Option<f64>,
    #[serde(default)]
    pub east: Option<f64>,
    #[serde(default)]
    pub west: Option<f64>,
}

impl FacadeWwrByOrientation {
    fn defaults() -> Self {
        Self {
            north: Some(0.15),
            south: Some(0.35),
            east: Some(0.25),
            west: Some(0.20),
        }
    }

    fn get(self, orient: Orientation) -> f64 {
        match orient {
            Orientation::North => self.north.unwrap_or(0.0),
            Orientation::South => self.south.unwrap_or(0.0),
            Orientation::East => self.east.unwrap_or(0.0),
            Orientation::West => self.west.unwrap_or(0.0),
        }
    }

    fn validate(self) -> Result<(), SteeringError> {
        for (label, val) in [
            ("north", self.north),
            ("south", self.south),
            ("east", self.east),
            ("west", self.west),
        ] {
            if let Some(w) = val
                && (!w.is_finite() || !(0.0..=0.85).contains(&w))
            {
                return Err(SteeringError::new(
                    "INVALID_WWR",
                    format!("facade_wwr_by_orientation.{label}={w} must be within 0.0..=0.85"),
                    "Supply finite window-to-wall ratios between 0.0 and 0.85",
                )
                .with_constraint("0.0 <= wwr <= 0.85")
                .with_measure(Some(format!("{w:.3}")), Some("0.0..=0.85".into())));
            }
        }
        Ok(())
    }
}

fn default_exterior_wall_thickness() -> f64 {
    0.24
}
fn default_interior_wall_thickness() -> f64 {
    0.12
}
fn default_true() -> bool {
    true
}
fn default_slab_thickness() -> f64 {
    0.20
}
fn default_door_width() -> f64 {
    0.90
}
fn default_door_height() -> f64 {
    2.10
}
fn default_window_sill() -> f64 {
    0.90
}
fn default_window_height() -> f64 {
    1.50
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompileZonesToBimParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    #[serde(default)]
    pub story: Option<u32>,
    #[serde(default)]
    pub zone_keys: Option<Vec<String>>,
    #[serde(default = "default_exterior_wall_thickness")]
    pub exterior_wall_thickness_m: f64,
    #[serde(default = "default_interior_wall_thickness")]
    pub interior_wall_thickness_m: f64,
    #[serde(default)]
    pub wall_height_m: Option<f64>,
    #[serde(default)]
    pub facade_wwr_by_orientation: Option<FacadeWwrByOrientation>,
    #[serde(default = "default_true")]
    pub generate_slabs: bool,
    #[serde(default = "default_slab_thickness")]
    pub slab_thickness_m: f64,
    #[serde(default = "default_door_width")]
    pub door_width_m: f64,
    #[serde(default = "default_door_height")]
    pub door_height_m: f64,
    #[serde(default = "default_window_sill")]
    pub window_sill_m: f64,
    #[serde(default = "default_window_height")]
    pub window_height_m: f64,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Orientation {
    North,
    South,
    East,
    West,
}

impl Orientation {
    fn code(self) -> &'static str {
        match self {
            Self::North => "N",
            Self::South => "S",
            Self::East => "E",
            Self::West => "W",
        }
    }
}

#[derive(Clone, Debug)]
struct ZoneInput {
    key: String,
    name: String,
    aliases: BTreeSet<String>,
    outline: Vec<Point>,
    bottom_offset: f64,
    height: f64,
}

#[derive(Clone, Copy, Debug)]
struct DirectedEdge {
    zone_idx: usize,
    t0: f64,
    t1: f64,
    /// +1 means outward normal is +Y (North) for horizontal, +X (East) for vertical.
    normal_sign: i8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CompiledSegment {
    horizontal: bool,
    axis_mm: i64,
    t0_mm: i64,
    t1_mm: i64,
    zone_keys: Vec<String>,
    /// `Some(orient)` for exterior wall, `None` for shared interior wall.
    exterior_orient: Option<Orientation>,
    edge_id: String,
}

#[derive(Clone, Debug)]
struct PlannedOpening {
    edge_id: String,
    zone_keys: Vec<String>,
    kind: OpeningKind,
    width: f64,
    height: f64,
    sill: f64,
    offset: f64,
    semantic_key: String,
    name: String,
}

#[derive(Clone, Debug)]
struct PlannedWall {
    segment: CompiledSegment,
    start: Point,
    end: Point,
    thickness: f64,
    height: f64,
    material: Material,
    semantic_key: String,
    name: String,
    openings: Vec<PlannedOpening>,
}

#[derive(Clone, Debug)]
struct PlannedSlab {
    zone_key: String,
    zone_name: String,
    edge_id: String,
    min: Point,
    max: Point,
    thickness: f64,
    contour: Option<SlabContour>,
    semantic_key: String,
}

fn quantize_mm(v: f64) -> i64 {
    (v / SNAP_M).round() as i64
}

fn signed_area(pts: &[Point]) -> f64 {
    let mut sum = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum
}

fn clean_orthogonal_ring(zone_key: &str, raw: &[Point]) -> Result<Vec<Point>, SteeringError> {
    let mut pts: Vec<Point> = Vec::with_capacity(raw.len());
    for p in raw {
        if !p.finite() {
            return Err(SteeringError::new(
                "INVALID_ZONE_GEOMETRY",
                format!("Zone {zone_key:?} contains non-finite vertex coordinates"),
                "Fix the zone outline coordinates before compiling",
            )
            .with_entities(vec![zone_key.to_owned()]));
        }
        if pts.last().is_none_or(|prev| prev.distance(*p) > EPS) {
            pts.push(*p);
        }
    }
    if pts.len() >= 2 && pts.first().unwrap().distance(*pts.last().unwrap()) <= EPS {
        pts.pop();
    }
    if pts.len() < 4 {
        return Err(SteeringError::new(
            "INVALID_ZONE_GEOMETRY",
            format!(
                "Zone {zone_key:?} must be a closed orthogonal polygon with at least 4 vertices (got {})",
                pts.len()
            ),
            "Provide a closed orthogonal Zone polygon",
        )
        .with_entities(vec![zone_key.to_owned()]));
    }
    // Check orthogonality on raw segments before removing collinear points.
    let n = pts.len();
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = (b.x - a.x).abs();
        let dy = (b.y - a.y).abs();
        if dx > EPS && dy > EPS {
            return Err(SteeringError::new(
                "UNSUPPORTED_NON_ORTHOGONAL_ZONE",
                format!(
                    "Zone {zone_key:?} edge {i} ({:.3},{:.3})->({:.3},{:.3}) is diagonal/non-orthogonal; oa_compile_zones_to_bim supports only orthogonal straight-edge closed Zones",
                    a.x, a.y, b.x, b.y
                ),
                "Align zone edges to the X/Y axes (orthogonal closed polygon) or model diagonal/curved walls via oa_lowlevel_catalog_exec",
            )
            .with_constraint("orthogonal straight-edge closed Zone only")
            .with_entities(vec![zone_key.to_owned()]));
        }
    }
    // Remove collinear mid-edge vertices.
    let mut simplified: Vec<Point> = Vec::with_capacity(pts.len());
    for i in 0..pts.len() {
        let prev = pts[(i + pts.len() - 1) % pts.len()];
        let curr = pts[i];
        let next = pts[(i + 1) % pts.len()];
        let same_x = (prev.x - curr.x).abs() <= EPS && (curr.x - next.x).abs() <= EPS;
        let same_y = (prev.y - curr.y).abs() <= EPS && (curr.y - next.y).abs() <= EPS;
        if !(same_x || same_y) {
            simplified.push(curr);
        }
    }
    if simplified.len() < 4 || signed_area(&simplified).abs() <= 1e-4 {
        return Err(SteeringError::new(
            "INVALID_ZONE_GEOMETRY",
            format!("Zone {zone_key:?} has degenerate or zero area after cleanup"),
            "Ensure the zone encloses a positive orthogonal area",
        )
        .with_entities(vec![zone_key.to_owned()]));
    }
    if signed_area(&simplified) < 0.0 {
        simplified.reverse();
    }
    Ok(simplified)
}

fn sanitize_token(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || "_.:/-".contains(ch) {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() { "item".into() } else { out }
}

fn make_semantic_key(prefix: &str, edge_id: &str, suffix: &str) -> String {
    let clean_edge = sanitize_token(edge_id).replace('+', "_");
    let raw = if suffix.is_empty() {
        format!("{prefix}.{clean_edge}")
    } else {
        format!("{prefix}.{clean_edge}.{suffix}")
    };
    if raw.len() <= crate::governance::SEMANTIC_KEY_MAX_LEN
        && crate::governance::validate_semantic_key(&raw).is_ok()
    {
        return raw;
    }
    let digest = format!("{:x}", Sha256::digest(raw.as_bytes()));
    let short_hash = &digest[..12];
    let budget = crate::governance::SEMANTIC_KEY_MAX_LEN - prefix.len() - 1 - 1 - short_hash.len();
    let tail: String = sanitize_token(suffix)
        .chars()
        .take(budget.min(16))
        .collect();
    if tail.is_empty() {
        format!("{prefix}.{short_hash}")
    } else {
        format!("{prefix}.{tail}.{short_hash}")
    }
}

fn validate_params(
    params: &CompileZonesToBimParams,
) -> Result<FacadeWwrByOrientation, SteeringError> {
    if !params.dry_run {
        validate_idempotency_key(params.idempotency_key.as_deref())?;
    }
    let check_range = |name: &str, v: f64, lo: f64, hi: f64| -> Result<(), SteeringError> {
        if !v.is_finite() || !(lo..=hi).contains(&v) {
            return Err(SteeringError::new(
                "INVALID_COMPILE_PARAM",
                format!("{name}={v} must be finite and within {lo}..={hi}"),
                format!("Set {name} within [{lo}, {hi}] metres"),
            )
            .with_measure(Some(format!("{v:.3}")), Some(format!("{lo}..={hi}"))));
        }
        Ok(())
    };
    check_range(
        "exterior_wall_thickness_m",
        params.exterior_wall_thickness_m,
        0.05,
        1.5,
    )?;
    check_range(
        "interior_wall_thickness_m",
        params.interior_wall_thickness_m,
        0.05,
        1.5,
    )?;
    if let Some(h) = params.wall_height_m {
        check_range("wall_height_m", h, 0.5, 50.0)?;
    }
    check_range("slab_thickness_m", params.slab_thickness_m, 0.05, 2.0)?;
    check_range("door_width_m", params.door_width_m, 0.4, 5.0)?;
    check_range("door_height_m", params.door_height_m, 1.0, 10.0)?;
    check_range("window_sill_m", params.window_sill_m, 0.0, 10.0)?;
    check_range("window_height_m", params.window_height_m, 0.3, 10.0)?;
    let wwr = params
        .facade_wwr_by_orientation
        .unwrap_or_else(FacadeWwrByOrientation::defaults);
    wwr.validate()?;
    Ok(wwr)
}

fn zone_canonical_key(el: &Element) -> String {
    el.semantic_key
        .clone()
        .unwrap_or_else(|| format!("zone:{}", el.id))
}

fn check_zone_human_locks(
    project: &Project,
    story: u32,
    zones: &[(&Element, ZoneInput)],
) -> Result<(), SteeringError> {
    for lock in &project.design_locks.locks {
        if lock.owner != LockOwner::Human || lock.kind == LockKind::ProgramLock {
            continue;
        }
        match &lock.target {
            LockTarget::Element {
                semantic_key,
                element_id,
            } => {
                if let Some((el, z)) = zones.iter().find(|(el, _)| {
                    element_id.is_some_and(|id| el.id == id)
                        || semantic_key
                            .as_deref()
                            .is_some_and(|k| el.semantic_key.as_deref() == Some(k))
                }) {
                    let bbox = element_xy_bbox(project, el, None);
                    let boundary =
                        bbox.map(|b| vec![[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]);
                    return Err(SteeringError::new(
                        "DESIGN_LOCK_VIOLATION",
                        format!(
                            "Compilation scope includes zone {:?} (element {}) protected by human lock {:?}",
                            z.key, el.id, lock.lock_id
                        ),
                        format!(
                            "Exclude zone {:?} from zone_keys or ask a human to release lock {:?}",
                            z.key, lock.lock_id
                        ),
                    )
                    .with_constraint("governance_lock_policy")
                    .with_entities(vec![z.key.clone(), format!("element:{}", el.id)])
                    .with_lock(lock.lock_id.clone(), boundary));
                }
            }
            LockTarget::Region {
                story: lock_story,
                polygon,
            } => {
                if lock_story.is_some_and(|s| s != story) || polygon.len() < 3 {
                    continue;
                }
                let lock_poly = geo::Polygon::new(
                    geo::LineString::new(
                        polygon
                            .iter()
                            .chain(polygon.first())
                            .map(|p| geo::Coord { x: p[0], y: p[1] })
                            .collect(),
                    ),
                    vec![],
                );
                use geo::Intersects;
                for (el, z) in zones {
                    if let Some(b) = element_xy_bbox(project, el, None) {
                        let rect = geo::Rect::new(
                            geo::Coord { x: b[0], y: b[1] },
                            geo::Coord {
                                x: b[2].max(b[0] + 1e-4),
                                y: b[3].max(b[1] + 1e-4),
                            },
                        );
                        if rect.intersects(&lock_poly) {
                            return Err(SteeringError::new(
                                "DESIGN_LOCK_VIOLATION",
                                format!(
                                    "Zone {:?} on story {story} intersects human {:?} lock region {:?}",
                                    z.key, lock.kind, lock.lock_id
                                ),
                                format!(
                                    "Exclude zone {:?} or move it outside the avoidance_boundary of lock {:?}",
                                    z.key, lock.lock_id
                                ),
                            )
                            .with_constraint("governance_lock_policy")
                            .with_entities(vec![z.key.clone(), format!("element:{}", el.id)])
                            .with_lock(lock.lock_id.clone(), Some(polygon.clone())));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn build_segments(
    zones: &[ZoneInput],
    north_angle_deg: f64,
) -> Result<Vec<CompiledSegment>, SteeringError> {
    let mut by_line: BTreeMap<(bool, i64), Vec<DirectedEdge>> = BTreeMap::new();
    for (idx, zone) in zones.iter().enumerate() {
        let n = zone.outline.len();
        for i in 0..n {
            let a = zone.outline[i];
            let b = zone.outline[(i + 1) % n];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            if dy.abs() <= EPS && dx.abs() > MIN_SEG_M {
                // CCW outward normal for (dx, dy) is (dy, -dx).
                let normal_sign = if dx > 0.0 { -1 } else { 1 };
                let (t0, t1) = if a.x <= b.x { (a.x, b.x) } else { (b.x, a.x) };
                let axis_mm = quantize_mm(0.5 * (a.y + b.y));
                by_line
                    .entry((true, axis_mm))
                    .or_default()
                    .push(DirectedEdge {
                        zone_idx: idx,
                        t0,
                        t1,
                        normal_sign,
                    });
            } else if dx.abs() <= EPS && dy.abs() > MIN_SEG_M {
                let normal_sign = if dy > 0.0 { 1 } else { -1 };
                let (t0, t1) = if a.y <= b.y { (a.y, b.y) } else { (b.y, a.y) };
                let axis_mm = quantize_mm(0.5 * (a.x + b.x));
                by_line
                    .entry((false, axis_mm))
                    .or_default()
                    .push(DirectedEdge {
                        zone_idx: idx,
                        t0,
                        t1,
                        normal_sign,
                    });
            }
        }
    }

    let mut segments = Vec::new();
    for ((horizontal, axis_mm), edges) in by_line {
        let mut splits_mm: Vec<i64> = Vec::new();
        for e in &edges {
            splits_mm.push(quantize_mm(e.t0));
            splits_mm.push(quantize_mm(e.t1));
        }
        splits_mm.sort_unstable();
        splits_mm.dedup();
        let mut raw_pieces: Vec<(i64, i64, Vec<String>, Option<Orientation>)> = Vec::new();
        for win in splits_mm.windows(2) {
            let s0 = win[0];
            let s1 = win[1];
            let mid = 0.5 * (s0 as f64 + s1 as f64) * SNAP_M;
            let len = (s1 - s0) as f64 * SNAP_M;
            if len <= MIN_SEG_M {
                continue;
            }
            let covering: Vec<&DirectedEdge> = edges
                .iter()
                .filter(|e| {
                    e.t0 <= mid + SNAP_M && e.t1 >= mid - SNAP_M && (e.t1 - e.t0) > MIN_SEG_M
                })
                .filter(|e| mid > e.t0 + EPS && mid < e.t1 - EPS)
                .collect();
            match covering.len() {
                0 => {}
                1 => {
                    let e = covering[0];
                    let normal_xy = match (horizontal, e.normal_sign) {
                        (true, 1) => [0.0, 1.0],
                        (true, _) => [0.0, -1.0],
                        (false, 1) => [1.0, 0.0],
                        (false, _) => [-1.0, 0.0],
                    };
                    let az = true_azimuth_deg(normal_xy, north_angle_deg);
                    let orient = if (45.0..135.0).contains(&az) {
                        Orientation::East
                    } else if (135.0..225.0).contains(&az) {
                        Orientation::South
                    } else if (225.0..315.0).contains(&az) {
                        Orientation::West
                    } else {
                        Orientation::North
                    };
                    raw_pieces.push((s0, s1, vec![zones[e.zone_idx].key.clone()], Some(orient)));
                }
                2 => {
                    if covering[0].normal_sign == covering[1].normal_sign {
                        let k0 = &zones[covering[0].zone_idx].key;
                        let k1 = &zones[covering[1].zone_idx].key;
                        return Err(SteeringError::new(
                            "OVERLAPPING_ZONES",
                            format!("Zones {k0:?} and {k1:?} share overlapping coincident edges with the same outward normal"),
                            "Separate overlapping zones so adjacent rooms meet edge-to-edge without overlapping interiors",
                        )
                        .with_entities(vec![k0.clone(), k1.clone()]));
                    }
                    let mut pair = vec![
                        zones[covering[0].zone_idx].key.clone(),
                        zones[covering[1].zone_idx].key.clone(),
                    ];
                    pair.sort();
                    pair.dedup();
                    raw_pieces.push((s0, s1, pair, None));
                }
                _ => {
                    let involved: Vec<String> = covering
                        .iter()
                        .map(|e| zones[e.zone_idx].key.clone())
                        .collect();
                    return Err(SteeringError::new(
                        "OVERLAPPING_ZONES",
                        format!("More than 2 zones overlap on edge axis {axis_mm}mm"),
                        "Ensure zones partition the story cleanly without overlaps",
                    )
                    .with_entities(involved));
                }
            }
        }
        // Merge consecutive pieces with identical ownership and orientation.
        let mut merged: Vec<(i64, i64, Vec<String>, Option<Orientation>)> = Vec::new();
        for piece in raw_pieces {
            if let Some(last) = merged.last_mut()
                && last.1 == piece.0
                && last.2 == piece.2
                && last.3 == piece.3
            {
                last.1 = piece.1;
            } else {
                merged.push(piece);
            }
        }
        for (t0_mm, t1_mm, zone_keys, exterior_orient) in merged {
            let edge_id = match exterior_orient {
                Some(orient) => format!(
                    "ext:{}:{}:{axis_mm}:{t0_mm}..{t1_mm}",
                    zone_keys[0],
                    orient.code()
                ),
                None => format!(
                    "int:{}:{}:{axis_mm}:{t0_mm}..{t1_mm}",
                    zone_keys.join("+"),
                    if horizontal { "H" } else { "V" }
                ),
            };
            segments.push(CompiledSegment {
                horizontal,
                axis_mm,
                t0_mm,
                t1_mm,
                zone_keys,
                exterior_orient,
                edge_id,
            });
        }
    }
    Ok(segments)
}

fn has_door_relation(project: &Project, za: &ZoneInput, zb: &ZoneInput) -> bool {
    for rel in &project.program_graph.relations {
        if !matches!(rel.kind, RelationKind::Flow | RelationKind::Adjacent) {
            continue;
        }
        let from_a = za.aliases.contains(&rel.from);
        let to_b = zb.aliases.contains(&rel.to);
        let from_b = zb.aliases.contains(&rel.from);
        let to_a = za.aliases.contains(&rel.to);
        if (from_a && to_b) || (from_b && to_a) {
            return true;
        }
    }
    false
}

fn plan_windows(
    seg: &CompiledSegment,
    wall_len: f64,
    wall_thickness: f64,
    wall_height: f64,
    wwr: f64,
    window_sill: f64,
    window_height: f64,
) -> Vec<PlannedOpening> {
    if wwr <= 0.0 || window_sill + window_height > wall_height - 0.15 {
        return Vec::new();
    }
    let margin = (wall_thickness + 0.4).max(0.6);
    let usable = wall_len - 2.0 * margin;
    if usable < 0.6 {
        return Vec::new();
    }
    let target_total_w = (wwr * wall_len * wall_height / window_height).min(usable);
    if target_total_w < 0.55 {
        return Vec::new();
    }
    let pier = 0.30;
    let max_bay_w = 2.40;
    let count = (target_total_w / max_bay_w).ceil().max(1.0) as usize;
    let mut bay_w = target_total_w / count as f64;
    let mut n = count;
    while n > 1 && n as f64 * bay_w + (n - 1) as f64 * pier > usable {
        n -= 1;
        bay_w = (usable - (n.saturating_sub(1)) as f64 * pier) / n as f64;
    }
    bay_w = bay_w.min(usable).min(max_bay_w);
    if bay_w < 0.55 {
        return Vec::new();
    }
    let total_span = n as f64 * bay_w + (n.saturating_sub(1)) as f64 * pier;
    let start_edge = 0.5 * (wall_len - total_span);
    let orient = seg.exterior_orient.map(Orientation::code).unwrap_or("X");
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let offset = start_edge + i as f64 * (bay_w + pier) + 0.5 * bay_w;
        out.push(PlannedOpening {
            edge_id: seg.edge_id.clone(),
            zone_keys: seg.zone_keys.clone(),
            kind: OpeningKind::Window,
            width: ((bay_w * 100.0).round() / 100.0).max(0.55),
            height: window_height,
            sill: window_sill,
            offset: (offset * 1000.0).round() / 1000.0,
            semantic_key: make_semantic_key("cmp.win", &seg.edge_id, &format!("{i}")),
            name: format!("Window {orient}-{i}"),
        });
    }
    out
}

fn new_compiled_element(
    id: u64,
    name: String,
    story: u32,
    material: Material,
    semantic_key: String,
    compiled_from: CompiledFrom,
    wall_settings: Option<WallSettings>,
    slab_contour: Option<SlabContour>,
    shape: Shape,
) -> Element {
    Element {
        worksheet: None,
        id,
        name,
        story,
        material,
        layer: ElementLayer(ARCHICAD_LAYER),
        renovation: RenovationStatus::New,
        design_option: None,
        wall_settings,
        wall_contour: None,
        slab_contour,
        opening_joinery: None,
        semantic_key: Some(semantic_key),
        manual_lock: false,
        scope: Some("compiled".into()),
        compiled_from: Some(compiled_from),
        manual_override: false,
        shape,
    }
}

fn is_in_compile_scope(el: &Element, story: u32, target_keys: &BTreeSet<String>) -> bool {
    el.story == story
        && el
            .compiled_from
            .as_ref()
            .is_some_and(|cf| cf.zone_keys.iter().any(|k| target_keys.contains(k)))
}

fn openings_overlap(a_off: f64, a_w: f64, b_off: f64, b_w: f64) -> bool {
    let a0 = a_off - 0.5 * a_w - 0.1;
    let a1 = a_off + 0.5 * a_w + 0.1;
    let b0 = b_off - 0.5 * b_w - 0.1;
    let b1 = b_off + 0.5 * b_w + 0.1;
    a0 < b1 && b0 < a1
}

fn verify_wall_joins(
    project: &Project,
    story: u32,
    max_thickness: f64,
) -> Result<usize, SteeringError> {
    let joins = wall_join2d::compute(project, story);
    let max_span = (3.0 * max_thickness).max(0.5) + 0.5;
    let mut joined_ends = 0usize;
    for (id, ends) in &joins.by_id {
        for end in ends.iter().flatten() {
            let (hi, lo) = *end;
            if !hi.finite() || !lo.finite() || hi.distance(lo) > max_span {
                return Err(SteeringError::new(
                    "WALL_JOIN_SPIKE",
                    format!(
                        "Compiled wall {id} produced degenerate join corner distance {:.3}m (limit {max_span:.3}m)",
                        hi.distance(lo)
                    ),
                    "Check zone dimensions and wall thickness so corner joins stay non-degenerate",
                )
                .with_entities(vec![format!("element:{id}")]));
            }
            joined_ends += 1;
        }
    }
    Ok(joined_ends)
}

pub fn compile_zones_to_bim(
    editor: &mut crate::editor::Editor,
    params: &CompileZonesToBimParams,
) -> Result<Value, SteeringError> {
    let wwr = validate_params(params)?;
    let story = params.story.unwrap_or(0);
    if !editor.project.stories.iter().any(|s| s.id == story) {
        return Err(SteeringError::new(
            "STORY_NOT_FOUND",
            format!("Story {story} does not exist in project"),
            "Pass a valid story id from oa_inspect_design_context",
        ));
    }

    let filter_keys: Option<BTreeSet<String>> = params.zone_keys.as_ref().map(|list| {
        list.iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    });

    let mut matched_zones: Vec<(&Element, ZoneInput)> = Vec::new();
    let mut seen_matched: BTreeSet<String> = BTreeSet::new();
    for el in &editor.project.elements {
        if el.story != story {
            continue;
        }
        let Shape::Zone { spec } = &el.shape else {
            continue;
        };
        let key = zone_canonical_key(el);
        let mut aliases = BTreeSet::new();
        aliases.insert(key.clone());
        aliases.insert(el.name.clone());
        aliases.insert(format!("zone:{}", el.id));
        if let Some(sk) = &el.semantic_key {
            aliases.insert(sk.clone());
            if let Some(stripped) = sk.strip_prefix("zone:") {
                aliases.insert(stripped.to_owned());
            }
            if let Some(stripped) = sk.strip_prefix("zone.") {
                aliases.insert(stripped.to_owned());
            }
        }
        if let Some(filter) = &filter_keys {
            let hit = filter.iter().any(|req| aliases.contains(req));
            if !hit {
                continue;
            }
            for req in filter {
                if aliases.contains(req) {
                    seen_matched.insert(req.clone());
                }
            }
        }
        if !spec.holes.is_empty() {
            return Err(SteeringError::new(
                "UNSUPPORTED_ZONE_GEOMETRY",
                format!(
                    "Zone {key:?} contains inner holes; oa_compile_zones_to_bim supports only simple closed orthogonal Zones without holes"
                ),
                "Remove holes from the Zone before compiling or model courtyard walls manually",
            )
            .with_entities(vec![key]));
        }
        let outline = clean_orthogonal_ring(&key, &spec.outline)?;
        matched_zones.push((
            el,
            ZoneInput {
                key,
                name: el.name.clone(),
                aliases,
                outline,
                bottom_offset: spec.bottom_offset,
                height: params.wall_height_m.unwrap_or(spec.height).max(0.5),
            },
        ));
    }
    if let Some(filter) = &filter_keys {
        let missing: Vec<String> = filter
            .iter()
            .filter(|k| !seen_matched.contains(*k))
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(SteeringError::new(
                "ZONE_NOT_FOUND",
                format!("Requested zone_keys not found on story {story}: {missing:?}"),
                "Call oa_inspect_design_context(scope=['zones']) to list available zone keys",
            )
            .with_entities(missing));
        }
    }
    if matched_zones.is_empty() {
        return Err(SteeringError::new(
            "NO_ZONES_TO_COMPILE",
            format!("No Zone elements found on story {story} to compile"),
            "Create closed orthogonal Zone elements on the target story first",
        ));
    }

    // Hard-reject if selected zones touch any human DesignLock (even on dry_run).
    check_zone_human_locks(&editor.project, story, &matched_zones)?;

    let target_zone_keys: BTreeSet<String> =
        matched_zones.iter().map(|(_, z)| z.key.clone()).collect();
    let zones: Vec<ZoneInput> = matched_zones.into_iter().map(|(_, z)| z).collect();

    // Refuse curved existing compiled walls in scope rather than silently rewriting them.
    for el in &editor.project.elements {
        if is_in_compile_scope(el, story, &target_zone_keys)
            && matches!(el.wall_contour, Some(WallContour::Arc { .. }))
        {
            return Err(SteeringError::new(
                "UNSUPPORTED_ARC_GEOMETRY",
                format!(
                    "Existing compiled wall {} carries a curved WallContour::Arc; oa_compile_zones_to_bim supports only straight orthogonal geometry",
                    el.id
                ),
                "Mark the curved wall manual_override=true or compile a different zone scope",
            )
            .with_entities(vec![format!("element:{}", el.id)]));
        }
    }

    let zone_height_by_key: BTreeMap<&str, f64> =
        zones.iter().map(|z| (z.key.as_str(), z.height)).collect();
    let north_angle_deg = project_north_angle_deg(&editor.project);
    let segments = build_segments(&zones, north_angle_deg)?;

    // Plan walls and exterior windows.
    let mut planned_walls: Vec<PlannedWall> = Vec::with_capacity(segments.len());
    for seg in &segments {
        let axis = seg.axis_mm as f64 * SNAP_M;
        let t0 = seg.t0_mm as f64 * SNAP_M;
        let t1 = seg.t1_mm as f64 * SNAP_M;
        let (start, end) = if seg.horizontal {
            (Point::new(t0, axis), Point::new(t1, axis))
        } else {
            (Point::new(axis, t0), Point::new(axis, t1))
        };
        let wall_len = start.distance(end);
        let wall_height = seg
            .zone_keys
            .iter()
            .filter_map(|k| zone_height_by_key.get(k.as_str()).copied())
            .fold(0.0_f64, f64::max)
            .max(params.wall_height_m.unwrap_or(3.0).min(0.5));
        let (thickness, material, prefix, label) = match seg.exterior_orient {
            Some(orient) => (
                params.exterior_wall_thickness_m,
                Material::Concrete,
                "cmp.ext",
                format!("Ext Wall {}", orient.code()),
            ),
            None => (
                params.interior_wall_thickness_m,
                Material::Plaster,
                "cmp.int",
                "Int Wall".into(),
            ),
        };
        let openings = match seg.exterior_orient {
            Some(orient) => plan_windows(
                seg,
                wall_len,
                thickness,
                wall_height,
                wwr.get(orient),
                params.window_sill_m,
                params.window_height_m,
            ),
            None => Vec::new(),
        };
        planned_walls.push(PlannedWall {
            semantic_key: make_semantic_key(prefix, &seg.edge_id, ""),
            name: label,
            segment: seg.clone(),
            start,
            end,
            thickness,
            height: wall_height,
            material,
            openings,
        });
    }

    // Plan one door on the longest shared interior wall for each adjacent/flow pair.
    let mut zone_pairs_with_doors: BTreeSet<(String, String)> = BTreeSet::new();
    for i in 0..zones.len() {
        for j in (i + 1)..zones.len() {
            if has_door_relation(&editor.project, &zones[i], &zones[j]) {
                let mut pair = [zones[i].key.clone(), zones[j].key.clone()];
                pair.sort();
                zone_pairs_with_doors.insert((pair[0].clone(), pair[1].clone()));
            }
        }
    }
    for (za, zb) in zone_pairs_with_doors {
        let best_idx = planned_walls
            .iter()
            .enumerate()
            .filter(|(_, w)| {
                w.segment.exterior_orient.is_none()
                    && w.segment.zone_keys.len() == 2
                    && w.segment.zone_keys[0] == za
                    && w.segment.zone_keys[1] == zb
            })
            .max_by(|(_, a), (_, b)| {
                a.start
                    .distance(a.end)
                    .partial_cmp(&b.start.distance(b.end))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(idx, _)| idx);
        if let Some(idx) = best_idx {
            let w = &mut planned_walls[idx];
            let wall_len = w.start.distance(w.end);
            let margin = (params
                .exterior_wall_thickness_m
                .max(params.interior_wall_thickness_m)
                + 0.3)
                .max(0.5);
            if wall_len >= params.door_width_m + 2.0 * margin
                && params.door_height_m <= w.height - 0.15
            {
                let offset = (wall_len * 0.5 * 1000.0).round() / 1000.0;
                w.openings.push(PlannedOpening {
                    edge_id: w.segment.edge_id.clone(),
                    zone_keys: w.segment.zone_keys.clone(),
                    kind: OpeningKind::Door,
                    width: params.door_width_m,
                    height: params.door_height_m,
                    sill: 0.0,
                    offset,
                    semantic_key: make_semantic_key("cmp.door", &w.segment.edge_id, "0"),
                    name: format!("Door {za}-{zb}"),
                });
            }
        }
    }

    // Plan optional slabs per zone.
    let mut planned_slabs: Vec<PlannedSlab> = Vec::new();
    if params.generate_slabs {
        for z in &zones {
            let (min, max) = crate::slab_geometry::bounds(&z.outline);
            let edge_id = format!("slab:{}", z.key);
            let contour = if z.outline.len() > 4 {
                Some(SlabContour {
                    points: z.outline.clone(),
                    elevation: z.bottom_offset,
                    ..Default::default()
                })
            } else {
                None
            };
            planned_slabs.push(PlannedSlab {
                zone_key: z.key.clone(),
                zone_name: z.name.clone(),
                edge_id: edge_id.clone(),
                min,
                max,
                thickness: params.slab_thickness_m,
                contour,
                semantic_key: make_semantic_key("cmp.slab", &edge_id, ""),
            });
        }
    }

    // Reconcile against existing elements on a staged clone.
    let mut staged = editor.project.clone();
    let mut protected_ids: BTreeSet<u64> = BTreeSet::new();
    let mut protected_host_wall_ids: BTreeSet<u64> = BTreeSet::new();
    let mut protected_by_edge_kind: BTreeSet<(String, &'static str)> = BTreeSet::new();
    let mut preserved: Vec<Value> = Vec::new();

    for el in &staged.elements {
        if !is_in_compile_scope(el, story, &target_zone_keys) {
            continue;
        }
        if el.manual_override || el.manual_lock {
            protected_ids.insert(el.id);
            if let Some(cf) = &el.compiled_from {
                protected_by_edge_kind.insert((cf.edge_id.clone(), el.kind()));
            }
            if let Shape::Opening { host_wall, .. } = el.shape {
                protected_host_wall_ids.insert(host_wall);
            }
            preserved.push(json!({
                "element_id": el.id,
                "kind": el.kind(),
                "semantic_key": el.semantic_key,
                "manual_override": el.manual_override,
                "manual_lock": el.manual_lock,
                "edge_id": el.compiled_from.as_ref().map(|cf| cf.edge_id.as_str()),
            }));
        }
    }

    let mut regenerable_wall_by_edge: BTreeMap<String, u64> = BTreeMap::new();
    let mut regenerable_slab_by_edge: BTreeMap<String, u64> = BTreeMap::new();
    let mut regenerable_opening_by_key: BTreeMap<String, u64> = BTreeMap::new();
    let mut protected_wall_by_edge: BTreeMap<String, u64> = BTreeMap::new();
    let mut protected_slab_by_edge: BTreeMap<String, u64> = BTreeMap::new();
    let mut existing_in_scope_ids: BTreeSet<u64> = BTreeSet::new();

    for el in &staged.elements {
        if !is_in_compile_scope(el, story, &target_zone_keys) {
            continue;
        }
        existing_in_scope_ids.insert(el.id);
        let is_prot = protected_ids.contains(&el.id);
        let edge = el.compiled_from.as_ref().map(|cf| cf.edge_id.clone());
        match &el.shape {
            Shape::Wall { .. } => {
                if let Some(eid) = edge {
                    if is_prot {
                        protected_wall_by_edge.insert(eid, el.id);
                    } else {
                        regenerable_wall_by_edge.insert(eid, el.id);
                    }
                }
            }
            Shape::Slab { .. } => {
                if let Some(eid) = edge {
                    if is_prot {
                        protected_slab_by_edge.insert(eid, el.id);
                    } else {
                        regenerable_slab_by_edge.insert(eid, el.id);
                    }
                }
            }
            Shape::Opening { .. } => {
                if !is_prot && let Some(sk) = &el.semantic_key {
                    regenerable_opening_by_key.insert(sk.clone(), el.id);
                }
            }
            _ => {}
        }
    }

    let mut kept_ids: BTreeSet<u64> = protected_ids.clone();
    kept_ids.extend(protected_host_wall_ids.iter().copied());
    let mut walls_count = 0usize;
    let mut windows_count = 0usize;
    let mut doors_count = 0usize;
    let mut slabs_count = 0usize;

    // Apply walls and openings.
    for pw in &planned_walls {
        let cf = CompiledFrom {
            zone_keys: pw.segment.zone_keys.clone(),
            edge_id: pw.segment.edge_id.clone(),
        };
        let host_wall_id = if let Some(&prot_id) = protected_wall_by_edge.get(&pw.segment.edge_id) {
            kept_ids.insert(prot_id);
            prot_id
        } else if let Some(&regen_id) = regenerable_wall_by_edge.get(&pw.segment.edge_id) {
            kept_ids.insert(regen_id);
            if !protected_host_wall_ids.contains(&regen_id)
                && let Some(el) = staged.elements.iter_mut().find(|e| e.id == regen_id)
            {
                el.name = pw.name.clone();
                el.material = pw.material;
                el.semantic_key = Some(pw.semantic_key.clone());
                el.compiled_from = Some(cf.clone());
                el.wall_settings = Some(WallSettings::default());
                el.shape = Shape::Wall {
                    start: pw.start,
                    end: pw.end,
                    thickness: pw.thickness,
                    height: pw.height,
                };
            }
            regen_id
        } else {
            let id = staged.next_id;
            staged.next_id = staged.next_id.checked_add(1).ok_or_else(|| {
                SteeringError::new(
                    "ELEMENT_ID_EXHAUSTED",
                    "Element ID space exhausted",
                    "Start a new project",
                )
            })?;
            staged.elements.push(new_compiled_element(
                id,
                pw.name.clone(),
                story,
                pw.material,
                pw.semantic_key.clone(),
                cf.clone(),
                Some(WallSettings::default()),
                None,
                Shape::Wall {
                    start: pw.start,
                    end: pw.end,
                    thickness: pw.thickness,
                    height: pw.height,
                },
            ));
            kept_ids.insert(id);
            id
        };
        walls_count += 1;

        // Collect protected opening intervals already sitting on this host wall.
        let mut occupied: Vec<(f64, f64)> = staged
            .elements
            .iter()
            .filter(|e| protected_ids.contains(&e.id))
            .filter_map(|e| match e.shape {
                Shape::Opening {
                    host_wall,
                    offset,
                    width,
                    ..
                } if host_wall == host_wall_id => Some((offset, width)),
                _ => None,
            })
            .collect();

        for po in &pw.openings {
            if protected_by_edge_kind.contains(&(po.edge_id.clone(), po.kind.name())) {
                continue;
            }
            if occupied
                .iter()
                .any(|&(off, w)| openings_overlap(off, w, po.offset, po.width))
            {
                continue;
            }
            let op_cf = CompiledFrom {
                zone_keys: po.zone_keys.clone(),
                edge_id: po.edge_id.clone(),
            };
            if let Some(&regen_id) = regenerable_opening_by_key.get(&po.semantic_key) {
                kept_ids.insert(regen_id);
                if let Some(el) = staged.elements.iter_mut().find(|e| e.id == regen_id) {
                    el.name = po.name.clone();
                    el.material = Material::Timber;
                    el.compiled_from = Some(op_cf);
                    el.shape = Shape::Opening {
                        host_wall: host_wall_id,
                        kind: po.kind,
                        width: po.width,
                        height: po.height,
                        sill: po.sill,
                        offset: po.offset,
                    };
                }
            } else {
                let id = staged.next_id;
                staged.next_id = staged.next_id.checked_add(1).ok_or_else(|| {
                    SteeringError::new(
                        "ELEMENT_ID_EXHAUSTED",
                        "Element ID space exhausted",
                        "Start a new project",
                    )
                })?;
                staged.elements.push(new_compiled_element(
                    id,
                    po.name.clone(),
                    story,
                    Material::Timber,
                    po.semantic_key.clone(),
                    op_cf,
                    None,
                    None,
                    Shape::Opening {
                        host_wall: host_wall_id,
                        kind: po.kind,
                        width: po.width,
                        height: po.height,
                        sill: po.sill,
                        offset: po.offset,
                    },
                ));
                kept_ids.insert(id);
            }
            occupied.push((po.offset, po.width));
            match po.kind {
                OpeningKind::Window => windows_count += 1,
                OpeningKind::Door => doors_count += 1,
                OpeningKind::Void => {}
            }
        }
    }

    // Apply slabs.
    for ps in &planned_slabs {
        let cf = CompiledFrom {
            zone_keys: vec![ps.zone_key.clone()],
            edge_id: ps.edge_id.clone(),
        };
        if let Some(&prot_id) = protected_slab_by_edge.get(&ps.edge_id) {
            kept_ids.insert(prot_id);
        } else if let Some(&regen_id) = regenerable_slab_by_edge.get(&ps.edge_id) {
            kept_ids.insert(regen_id);
            if let Some(el) = staged.elements.iter_mut().find(|e| e.id == regen_id) {
                el.name = format!("Slab {}", ps.zone_name);
                el.material = Material::Concrete;
                el.semantic_key = Some(ps.semantic_key.clone());
                el.compiled_from = Some(cf);
                el.slab_contour = ps.contour.clone();
                el.shape = Shape::Slab {
                    min: ps.min,
                    max: ps.max,
                    thickness: ps.thickness,
                    exclude_from_gfa: false,
                    corner_radius: 0.0,
                    top_chamfer: 0.0,
                };
            }
        } else {
            let id = staged.next_id;
            staged.next_id = staged.next_id.checked_add(1).ok_or_else(|| {
                SteeringError::new(
                    "ELEMENT_ID_EXHAUSTED",
                    "Element ID space exhausted",
                    "Start a new project",
                )
            })?;
            staged.elements.push(new_compiled_element(
                id,
                format!("Slab {}", ps.zone_name),
                story,
                Material::Concrete,
                ps.semantic_key.clone(),
                cf,
                None,
                ps.contour.clone(),
                Shape::Slab {
                    min: ps.min,
                    max: ps.max,
                    thickness: ps.thickness,
                    exclude_from_gfa: false,
                    corner_radius: 0.0,
                    top_chamfer: 0.0,
                },
            ));
            kept_ids.insert(id);
        }
        slabs_count += 1;
    }

    // Remove obsolete regenerable elements (never touch protected items or their hosts).
    let remove_ids: BTreeSet<u64> = existing_in_scope_ids
        .difference(&kept_ids)
        .copied()
        .collect();
    if !remove_ids.is_empty() {
        staged.elements.retain(|e| {
            if remove_ids.contains(&e.id) {
                return false;
            }
            if let Shape::Opening { host_wall, .. } = e.shape
                && remove_ids.contains(&host_wall)
                && !protected_ids.contains(&e.id)
            {
                return false;
            }
            true
        });
    }

    // Diff before vs staged for governance lock verification.
    let before_map: BTreeMap<u64, &Element> =
        editor.project.elements.iter().map(|e| (e.id, e)).collect();
    let after_map: BTreeMap<u64, &Element> = staged.elements.iter().map(|e| (e.id, e)).collect();
    let created_ids: Vec<u64> = after_map
        .keys()
        .copied()
        .filter(|id| !before_map.contains_key(id))
        .collect();
    let removed_ids: Vec<u64> = before_map
        .keys()
        .copied()
        .filter(|id| !after_map.contains_key(id))
        .collect();
    let updated_ids: Vec<u64> = after_map
        .iter()
        .filter_map(|(&id, after)| {
            before_map
                .get(&id)
                .is_some_and(|before| *before != *after)
                .then_some(id)
        })
        .collect();

    check_branch_promote_locks(
        &editor.project,
        &staged,
        &created_ids,
        &updated_ids,
        &removed_ids,
    )
    .map_err(SteeringError::from_governance)?;

    staged.validate().map_err(|msg| {
        SteeringError::new(
            "COMPILED_MODEL_INVALID",
            format!("Compiled BIM geometry failed validation: {msg}"),
            "Adjust opening/wall dimensions or mark conflicting elements manual_override=true",
        )
    })?;

    let wall_join_count = verify_wall_joins(
        &staged,
        story,
        params
            .exterior_wall_thickness_m
            .max(params.interior_wall_thickness_m),
    )?;

    let summary = json!({
        "story": story,
        "zones_compiled": zones.len(),
        "walls": walls_count,
        "windows": windows_count,
        "doors": doors_count,
        "slabs": slabs_count,
        "created_count": created_ids.len(),
        "updated_count": updated_ids.len(),
        "removed_count": removed_ids.len(),
        "preserved_count": preserved.len(),
        "wall_joins_verified": true,
        "wall_join_count": wall_join_count,
    });

    if params.dry_run {
        return Ok(json!({
            "status": "dry_run",
            "applied": false,
            "revision": editor.revision,
            "summary": summary,
            "created_ids": created_ids,
            "updated_ids": updated_ids,
            "removed_ids": removed_ids,
            "preserved": preserved,
        }));
    }

    let semantic_input = json!({
        "story": story,
        "zone_keys": params.zone_keys,
        "exterior_wall_thickness_m": params.exterior_wall_thickness_m,
        "interior_wall_thickness_m": params.interior_wall_thickness_m,
        "wall_height_m": params.wall_height_m,
        "facade_wwr_by_orientation": params.facade_wwr_by_orientation,
        "generate_slabs": params.generate_slabs,
        "slab_thickness_m": params.slab_thickness_m,
        "door_width_m": params.door_width_m,
        "door_height_m": params.door_height_m,
        "window_sill_m": params.window_sill_m,
        "window_height_m": params.window_height_m,
    });
    let input_digest = crate::receipt::digest_value(&semantic_input);
    let before_project = editor.project.clone();
    let delta = crate::command::ProjectDelta::between(&before_project, &staged);
    let mut edits = delta.elements;
    edits.sort_by_key(|edit| edit.id);
    let operations: Vec<Value> = edits
        .iter()
        .map(|edit| {
            let operation = match (&edit.before, &edit.after) {
                (None, Some(_)) => "add_element",
                (Some(_), None) => "remove_element",
                _ => "update_element",
            };
            let element = edit.after.as_ref().or(edit.before.as_ref());
            json!({
                "operation": operation,
                "element_id": edit.id,
                "properties": element.map(crate::receipt::element_property_snapshot),
            })
        })
        .collect();
    let fingerprint = crate::receipt::replay_fingerprint(
        &semantic_input,
        &serde_json::to_value(&operations).unwrap_or_default(),
    );
    let key = params.idempotency_key.as_deref().unwrap_or_default().trim();
    let request_id = format!("oadp-compile-{key}");
    let prepared = editor
        .prepare_project_replacement(editor.revision, staged)
        .map_err(|e| {
            SteeringError::new(
                "COMPILE_COMMIT_FAILED",
                format!("Atomic compile commit failed: {}", e.message),
                "Inspect reported conflict and retry",
            )
        })?;
    let change_receipt = editor.commit_change(&request_id, &prepared).map_err(|e| {
        SteeringError::new(
            "COMPILE_COMMIT_FAILED",
            format!("Atomic compile commit failed: {}", e.message),
            "Inspect reported conflict and retry",
        )
    })?;
    let undo_ref = crate::receipt::ReceiptUndoRef::from_command(
        change_receipt.request_id.clone(),
        change_receipt.revision_before,
        change_receipt.revision_after,
    );
    let receipt = crate::receipt::proposal_apply_receipt(
        &before_project,
        &editor.project,
        Some(key.to_owned()),
        input_digest,
        fingerprint,
        undo_ref,
    );

    Ok(json!({
        "status": "compiled",
        "applied": true,
        "revision": editor.revision,
        "idempotency_key": params.idempotency_key,
        "summary": summary,
        "created_ids": created_ids,
        "updated_ids": updated_ids,
        "removed_ids": removed_ids,
        "preserved": preserved,
        "receipt": receipt,
    }))
}

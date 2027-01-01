//! Independent parametric straight-flight stair geometry.
//!
//! The input is a small OpenArchi domain object, not an AutoCAD entity set. The
//! generator returns plan/detail curves and a closed, triangulated 3D solid.

use crate::model::Point;
use glam::DVec3;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StairKind {
    #[default]
    Straight,
    UTurn,
    LTurn,
}

impl StairKind {
    pub fn is_straight(&self) -> bool {
        matches!(self, Self::Straight)
    }
}

fn serde_kind_is_straight(kind: &StairKind) -> bool {
    kind.is_straight()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StairSpec {
    pub start: Point,
    pub end: Point,
    pub width: f64,
    pub total_rise: f64,
    pub risers: u16,
    pub slab_thickness: f64,
    pub handrail_height: f64,
    /// Two-flight U/L turn variants. Omitted/`straight` keeps every historic
    /// straight-flight document byte-identical on serialisation.
    #[serde(default, skip_serializing_if = "serde_kind_is_straight")]
    pub kind: StairKind,
    /// Optional vertical offset of the stair start datum relative to the owning
    /// story elevation (metres). Negative values support suspended / split-level
    /// flights. Omitted when 0.0 so historic stair documents serialize identically.
    #[serde(default, skip_serializing_if = "crate::beam::is_zero")]
    pub bottom_offset: f64,
}

impl Default for StairSpec {
    fn default() -> Self {
        Self {
            start: Point::new(0.0, 0.0),
            end: Point::new(4.8, 0.0),
            width: 1.1,
            total_rise: 3.2,
            risers: 18,
            slab_thickness: 0.10,
            handrail_height: 1.0,
            kind: StairKind::Straight,
            bottom_offset: 0.0,
        }
    }
}

impl StairSpec {
    pub fn plan_area_m2(&self) -> f64 {
        match self.kind {
            StairKind::Straight => self.start.distance(self.end) * self.width,
            StairKind::LTurn => {
                let (u, v) = self.turn_extents();
                self.width * (u + v - self.width)
            }
            StairKind::UTurn => {
                let (u, v) = self.turn_extents();
                self.width * (2. * v + u - 2. * self.width)
            }
        }
    }
    /// Exact prism section integral; call after parameter validation.
    pub fn material_volume_m3(&self) -> f64 {
        if self.kind != StairKind::Straight {
            return turn_grid(self)
                .map(|grid| {
                    let mut volume = 0.;
                    for i in 0..grid.us.len().saturating_sub(1) {
                        for j in 0..grid.vs.len().saturating_sub(1) {
                            if let Some(top) = grid.tops[i][j] {
                                volume += (grid.us[i + 1] - grid.us[i])
                                    * (grid.vs[j + 1] - grid.vs[j])
                                    * top;
                            }
                        }
                    }
                    volume
                })
                .unwrap_or(0.);
        }
        let run = self.start.distance(self.end);
        self.width
            * run
            * (self.slab_thickness * run.hypot(self.total_rise) / run
                + self.total_rise / (2. * f64::from(self.risers)))
    }
    /// Absolute local extents (U along world X, V along world Y, flight width).
    pub fn turn_extents(&self) -> (f64, f64) {
        (
            (self.end.x - self.start.x).abs(),
            (self.end.y - self.start.y).abs(),
        )
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.kind != StairKind::Straight {
            return self.validate_turn();
        }
        let run = self.start.distance(self.end);
        if !self.start.finite()
            || !self.end.finite()
            || !run.is_finite()
            || !crate::precision::length_meets_minimum(
                run,
                0.3,
                self.start
                    .x
                    .abs()
                    .max(self.start.y.abs())
                    .max(self.end.x.abs())
                    .max(self.end.y.abs()),
            )
        {
            return Err("stair run must be at least 0.30 m and have finite endpoints");
        }
        if !self.width.is_finite() || !(0.5..=5.0).contains(&self.width) {
            return Err("stair width must be between 0.50 m and 5.00 m");
        }
        if !self.total_rise.is_finite() || !(0.1..=10.0).contains(&self.total_rise) {
            return Err("stair rise must be between 0.10 m and 10.00 m");
        }
        if !(2..=100).contains(&self.risers) {
            return Err("stair must have between 2 and 100 risers");
        }
        if !self.slab_thickness.is_finite() || !(0.05..=0.5).contains(&self.slab_thickness) {
            return Err("stair slab thickness must be between 0.05 m and 0.50 m");
        }
        if !self.handrail_height.is_finite() || !(0.5..=1.5).contains(&self.handrail_height) {
            return Err("handrail height must be between 0.50 m and 1.50 m");
        }
        if !self.bottom_offset.is_finite() || !(-100.0..=100.0).contains(&self.bottom_offset) {
            return Err("stair bottom_offset must be finite and within -100..=100 m");
        }
        Ok(())
    }
    fn validate_turn(&self) -> Result<(), &'static str> {
        if !self.start.finite() || !self.end.finite() {
            return Err("turn stair endpoints must be finite");
        }
        if !self.width.is_finite() || !(0.5..=5.0).contains(&self.width) {
            return Err("stair width must be between 0.50 m and 5.00 m");
        }
        if !self.total_rise.is_finite() || !(0.1..=10.0).contains(&self.total_rise) {
            return Err("stair rise must be between 0.10 m and 10.00 m");
        }
        if !(2..=100).contains(&self.risers) {
            return Err("stair must have between 2 and 100 risers");
        }
        if !self.slab_thickness.is_finite() || !(0.05..=0.5).contains(&self.slab_thickness) {
            return Err("stair slab thickness must be between 0.05 m and 0.50 m");
        }
        if !self.handrail_height.is_finite() || !(0.5..=1.5).contains(&self.handrail_height) {
            return Err("handrail height must be between 0.50 m and 1.50 m");
        }
        if !self.bottom_offset.is_finite() || !(-100.0..=100.0).contains(&self.bottom_offset) {
            return Err("stair bottom_offset must be finite and within -100..=100 m");
        }
        let (u, v) = self.turn_extents();
        let w = self.width;
        match self.kind {
            StairKind::LTurn => {
                if u < w + 0.3 || v < w + 0.3 {
                    return Err(
                        "L-turn stair bounding rectangle needs at least width + 0.30 m on both axes",
                    );
                }
            }
            StairKind::UTurn => {
                if u < 2. * w || v < w + 0.3 {
                    return Err(
                        "U-turn stair bounding rectangle needs at least 2*width across and width + 0.30 m deep",
                    );
                }
            }
            StairKind::Straight => {}
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StairGeometry {
    /// Four corners of the (bounding) plan footprint, ordered around the boundary.
    pub footprint: [Point; 4],
    /// Real plan boundary: identical to `footprint` for a straight flight and a
    /// true L/U outline for turn stairs (never the bounding rectangle).
    pub plan_outline: Vec<Point>,
    /// One line across the stair width at each riser.
    pub tread_lines: Vec<[Point; 2]>,
    /// Closed prism surface triangles in project coordinates.
    pub triangles: Vec<[DVec3; 3]>,
    /// Architectural section edges without triangulation diagonals.
    pub edges: Vec<[DVec3; 2]>,
    /// Sloped handrail centerlines, one pair per flight and side.
    pub handrails: Vec<[DVec3; 2]>,
    /// Stair side section profile in (run distance, elevation above base).
    /// Empty for two-flight turn stairs, which clip with the shared solid
    /// half-space machinery instead of the straight section sweep.
    pub section: Vec<[f64; 2]>,
    /// One cap connectivity shared by body and clipping cells.
    pub section_triangles: Vec<[usize; 3]>,
}

/// Shared rectangular cell decomposition of an L/U turn stair. `us`/`vs` are
/// local (axis-aligned bounding rectangle) coordinates; `tops[i][j]` is the
/// stepped top height above the base of the cell at `[us[i],us[i+1]] x
/// `[vs[j],vs[j+1]]`, or `None` outside the true plan footprint.
struct TurnGrid {
    us: Vec<f64>,
    vs: Vec<f64>,
    tops: Vec<Vec<Option<f64>>>,
    n1: u16,
    n2: u16,
    step_rise: f64,
}

fn sorted_unique(mut values: Vec<f64>) -> Vec<f64> {
    values.sort_by(|a, b| a.total_cmp(b));
    values.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
    values
}

fn split_risers(spec: &StairSpec) -> (u16, u16, f64, f64) {
    let (u, v) = spec.turn_extents();
    let w = spec.width;
    let (l1, l2) = match spec.kind {
        StairKind::UTurn => (v - w, v - w),
        _ => (u - w, v - w),
    };
    let risers = spec.risers as f64;
    let n1 = ((risers * l1 / (l1 + l2)).round() as i64)
        .clamp(1, i64::from(spec.risers.saturating_sub(1)).max(1)) as u16;
    let n1 = n1.min(spec.risers.saturating_sub(1)).max(1);
    (n1, spec.risers - n1, l1, l2)
}

fn turn_grid(spec: &StairSpec) -> Result<TurnGrid, &'static str> {
    spec.validate()?;
    if spec.kind == StairKind::Straight {
        return Err("straight stair has no turn grid");
    }
    let (u, v) = spec.turn_extents();
    let w = spec.width;
    let (n1, n2, l1, l2) = split_risers(spec);
    let step_rise = spec.total_rise / f64::from(spec.risers);
    let (us, vs) = match spec.kind {
        StairKind::LTurn => {
            let mut us = vec![0.];
            for i in 1..n1 {
                us.push(f64::from(i) / f64::from(n1) * l1);
            }
            us.extend([l1, u]);
            let mut vs = vec![0., w];
            for j in 1..n2 {
                vs.push(w + f64::from(j) / f64::from(n2) * l2);
            }
            vs.push(v);
            (sorted_unique(us), sorted_unique(vs))
        }
        StairKind::UTurn => {
            let us = vec![0., w, u - w, u];
            let mut vs = vec![0.];
            for i in 1..n1 {
                vs.push(f64::from(i) / f64::from(n1) * l1);
            }
            vs.push(l1);
            for j in 1..n2 {
                vs.push(l1 - f64::from(j) / f64::from(n2) * l2);
            }
            vs.push(v);
            (sorted_unique(us), sorted_unique(vs))
        }
        StairKind::Straight => unreachable!(),
    };
    let mut tops = vec![vec![None; vs.len().saturating_sub(1)]; us.len().saturating_sub(1)];
    for i in 0..us.len().saturating_sub(1) {
        let uc = (us[i] + us[i + 1]) * 0.5;
        for j in 0..vs.len().saturating_sub(1) {
            let vc = (vs[j] + vs[j + 1]) * 0.5;
            tops[i][j] = match spec.kind {
                StairKind::LTurn => {
                    if vc < w {
                        if uc < l1 {
                            let k = ((uc / l1) * f64::from(n1)).floor();
                            Some((k.min(f64::from(n1 - 1)) + 1.) * step_rise)
                        } else {
                            Some(f64::from(n1) * step_rise)
                        }
                    } else if uc > u - w {
                        let k = (((vc - w) / l2) * f64::from(n2)).floor();
                        Some((f64::from(n1) + k.min(f64::from(n2 - 1)) + 1.) * step_rise)
                    } else {
                        None
                    }
                }
                StairKind::UTurn => {
                    if vc >= l1 {
                        Some(f64::from(n1) * step_rise)
                    } else if uc < w {
                        let k = ((vc / l1) * f64::from(n1)).floor();
                        Some((k.min(f64::from(n1 - 1)) + 1.) * step_rise)
                    } else if uc > u - w {
                        let d = l1 - vc;
                        let k = ((d / l2) * f64::from(n2)).floor();
                        Some((f64::from(n1) + k.min(f64::from(n2 - 1)) + 1.) * step_rise)
                    } else {
                        None
                    }
                }
                StairKind::Straight => None,
            };
        }
    }
    Ok(TurnGrid {
        us,
        vs,
        tops,
        n1,
        n2,
        step_rise,
    })
}

pub fn generate_source(
    spec: &StairSpec,
    base_elevation: f64,
) -> Result<StairGeometry, &'static str> {
    spec.validate()?;
    let effective_base = base_elevation + spec.bottom_offset;
    if !base_elevation.is_finite() || !effective_base.is_finite() {
        return Err("base elevation must be finite");
    }
    if spec.kind != StairKind::Straight {
        return generate_turn_source(spec, effective_base);
    }

    let dx = spec.end.x - spec.start.x;
    let dy = spec.end.y - spec.start.y;
    let run = dx.hypot(dy);
    let ux = dx / run;
    let uy = dy / run;
    let nx = -uy;
    let ny = ux;
    let world = |along: f64, across: f64| {
        Point::new(
            spec.start.x + ux * along + nx * across,
            spec.start.y + uy * along + ny * across,
        )
    };
    let step_run = run / f64::from(spec.risers);
    let step_rise = spec.total_rise / f64::from(spec.risers);
    let soffit_drop = spec.slab_thickness * run.hypot(spec.total_rise) / run;

    // Walk the stepped upper profile and close it with a sloped soffit. This
    // yields a solid stair body with flat treads, vertical risers and a soffit
    // parallel to the flight slope at the requested normal thickness.
    let mut section = vec![[0.0, -soffit_drop], [0.0, 0.0], [0.0, step_rise]];
    for i in 1..=spec.risers {
        let x = f64::from(i) * step_run;
        let z = f64::from(i) * step_rise;
        section.push([x, z]);
        if i < spec.risers {
            section.push([x, f64::from(i + 1) * step_rise]);
        }
    }
    section.push([run, spec.total_rise - soffit_drop]);

    let footprint = [
        world(0.0, 0.0),
        world(run, 0.0),
        world(run, spec.width),
        world(0.0, spec.width),
    ];
    let tread_lines = (1..=spec.risers)
        .map(|i| {
            let p = world(f64::from(i) * step_run, 0.0);
            let q = world(f64::from(i) * step_run, spec.width);
            [p, q]
        })
        .collect();

    let at = |run_pos: f64, across: f64, z: f64| {
        let p = world(run_pos, across);
        DVec3::new(p.x, p.y, effective_base + z)
    };
    let mut triangles = Vec::new();
    let mut edges = Vec::new();
    // Side faces along the complete section perimeter.
    for i in 0..section.len() {
        let a = section[i];
        let b = section[(i + 1) % section.len()];
        let a0 = at(a[0], 0.0, a[1]);
        let b0 = at(b[0], 0.0, b[1]);
        let b1 = at(b[0], spec.width, b[1]);
        let a1 = at(a[0], spec.width, a[1]);
        triangles.extend([[a0, b0, b1], [a0, b1, a1]]);
        edges.extend([[a0, b0], [a1, b1]]);
    }

    // Ear clipping triangulates the concave side profile for both end caps.
    let cap_tris = triangulate(&section).ok_or("could not triangulate stair profile")?;
    for &[a, b, c] in &cap_tris {
        let p = section[a];
        let q = section[b];
        let r = section[c];
        triangles.push([
            at(r[0], 0.0, r[1]),
            at(q[0], 0.0, q[1]),
            at(p[0], 0.0, p[1]),
        ]);
        triangles.push([
            at(p[0], spec.width, p[1]),
            at(q[0], spec.width, q[1]),
            at(r[0], spec.width, r[1]),
        ]);
    }
    for point in &section {
        edges.push([
            at(point[0], 0.0, point[1]),
            at(point[0], spec.width, point[1]),
        ]);
    }

    let rail_start_z = step_rise + spec.handrail_height;
    let rail_end_z = spec.total_rise + spec.handrail_height;
    let inset = (spec.width * 0.08).min(0.08);
    let handrails = [
        [at(0.0, inset, rail_start_z), at(run, inset, rail_end_z)],
        [
            at(0.0, spec.width - inset, rail_start_z),
            at(run, spec.width - inset, rail_end_z),
        ],
    ];

    Ok(StairGeometry {
        footprint,
        plan_outline: footprint.to_vec(),
        tread_lines,
        triangles,
        edges,
        handrails: handrails.to_vec(),
        section,
        section_triangles: cap_tris,
    })
}

/// Build a closed, manifold two-flight turn stair as the boundary of the union
/// of axis-aligned rectangular cells. Each cell is a solid column from the
/// base elevation to its tread/landing height; shared boundaries emit exactly
/// one face, so every edge has two opposite neighbouring faces.
fn generate_turn_source(spec: &StairSpec, base: f64) -> Result<StairGeometry, &'static str> {
    let grid = turn_grid(spec)?;
    let (u, v) = spec.turn_extents();
    let w = spec.width;
    let sx = if spec.end.x >= spec.start.x {
        1.0
    } else {
        -1.0
    };
    let sy = if spec.end.y >= spec.start.y {
        1.0
    } else {
        -1.0
    };
    let map = |uu: f64, vv: f64| Point::new(spec.start.x + sx * uu, spec.start.y + sy * vv);
    let at = |uu: f64, vv: f64, z: f64| {
        let p = map(uu, vv);
        DVec3::new(p.x, p.y, base + z)
    };
    let flip = sx * sy < 0.;
    let mut triangles: Vec<[DVec3; 3]> = Vec::new();
    let mut quad = |a: DVec3, b: DVec3, c: DVec3, d: DVec3| {
        let mut t1 = [a, b, c];
        let mut t2 = [a, c, d];
        if flip {
            t1.swap(1, 2);
            t2.swap(1, 2);
        }
        triangles.push(t1);
        triangles.push(t2);
    };
    let nu = grid.us.len().saturating_sub(1);
    let nv = grid.vs.len().saturating_sub(1);
    // Top and bottom faces: one quad per solid cell. Adjacent equal-height top
    // quads share edges with opposite winding, which is a valid manifold.
    for i in 0..nu {
        for j in 0..nv {
            let Some(h) = grid.tops[i][j] else {
                continue;
            };
            let (u0, u1) = (grid.us[i], grid.us[i + 1]);
            let (v0, v1) = (grid.vs[j], grid.vs[j + 1]);
            quad(at(u0, v0, h), at(u1, v0, h), at(u1, v1, h), at(u0, v1, h));
            quad(
                at(u0, v0, 0.),
                at(u0, v1, 0.),
                at(u1, v1, 0.),
                at(u1, v0, 0.),
            );
        }
    }
    // Vertical walls: decompose Z into global height bands. In each band
    // `[lo, hi]` the horizontal cross-section is the union of cells whose top
    // reaches `hi`; its boundary is emitted as conforming rectangles. Because
    // every band uses the same global Z splits, adjacent walls share exact
    // vertices instead of partially overlapping edges (no T-junctions).
    let mut levels: Vec<f64> = vec![0.];
    for cell in grid.tops.iter().flatten().flatten() {
        levels.push(*cell);
    }
    levels.sort_by(|a, b| a.total_cmp(b));
    levels.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
    for k in 1..levels.len() {
        let lo = levels[k - 1];
        let hi = levels[k];
        let inside = |i: usize, j: usize| -> bool {
            i < nu && j < nv && grid.tops[i][j].is_some_and(|t| t >= hi - 1e-9)
        };
        for i in 0..nu {
            for j in 0..nv {
                if !inside(i, j) {
                    continue;
                }
                let (u0, u1) = (grid.us[i], grid.us[i + 1]);
                let (v0, v1) = (grid.vs[j], grid.vs[j + 1]);
                if i == 0 || !inside(i - 1, j) {
                    quad(
                        at(u0, v0, lo),
                        at(u0, v0, hi),
                        at(u0, v1, hi),
                        at(u0, v1, lo),
                    );
                }
                if i + 1 >= nu || !inside(i + 1, j) {
                    quad(
                        at(u1, v0, lo),
                        at(u1, v1, lo),
                        at(u1, v1, hi),
                        at(u1, v0, hi),
                    );
                }
                if j == 0 || !inside(i, j - 1) {
                    quad(
                        at(u0, v0, lo),
                        at(u1, v0, lo),
                        at(u1, v0, hi),
                        at(u0, v0, hi),
                    );
                }
                if j + 1 >= nv || !inside(i, j + 1) {
                    quad(
                        at(u0, v1, lo),
                        at(u0, v1, hi),
                        at(u1, v1, hi),
                        at(u1, v1, lo),
                    );
                }
            }
        }
    }
    let edges = crate::gsm::instance::feature_edges(&triangles);
    let mut tread_lines = Vec::new();
    let l1 = if spec.kind == StairKind::UTurn {
        v - w
    } else {
        u - w
    };
    let l2 = v - w;
    match spec.kind {
        StairKind::LTurn => {
            for i in 1..=grid.n1 {
                let uu = f64::from(i) / f64::from(grid.n1) * l1;
                tread_lines.push([map(uu, 0.), map(uu, w)]);
            }
            for j in 1..=grid.n2 {
                let vv = w + f64::from(j) / f64::from(grid.n2) * l2;
                tread_lines.push([map(u - w, vv), map(u, vv)]);
            }
        }
        StairKind::UTurn => {
            for i in 1..=grid.n1 {
                let vv = f64::from(i) / f64::from(grid.n1) * l1;
                tread_lines.push([map(0., vv), map(w, vv)]);
            }
            for j in 1..=grid.n2 {
                let vv = l1 - f64::from(j) / f64::from(grid.n2) * l2;
                tread_lines.push([map(u - w, vv), map(u, vv)]);
            }
        }
        StairKind::Straight => {}
    }
    let inset = (w * 0.08).min(0.08);
    let mut handrails = Vec::new();
    let h = spec.handrail_height;
    match spec.kind {
        StairKind::LTurn => {
            let z1 = grid.step_rise + h;
            let zt = f64::from(grid.n1) * grid.step_rise + h;
            let zend = spec.total_rise + h;
            for across in [inset, w - inset] {
                handrails.push([at(0., across, z1), at(l1, across, zt)]);
                handrails.push([at(u - w + across, w, zt), at(u - w + across, v, zend)]);
            }
        }
        StairKind::UTurn => {
            let z1 = grid.step_rise + h;
            let zt = f64::from(grid.n1) * grid.step_rise + h;
            let zend = spec.total_rise + h;
            for across in [inset, w - inset] {
                handrails.push([at(across, 0., z1), at(across, l1, zt)]);
                handrails.push([at(u - w + across, l1, zt), at(u - w + across, 0., zend)]);
            }
        }
        StairKind::Straight => {}
    }
    let local_outline: Vec<(f64, f64)> = match spec.kind {
        StairKind::LTurn => vec![(0., 0.), (u, 0.), (u, v), (u - w, v), (u - w, w), (0., w)],
        StairKind::UTurn => {
            if u - 2. * w <= 1e-9 {
                vec![(0., 0.), (u, 0.), (u, v), (0., v)]
            } else {
                vec![
                    (0., 0.),
                    (w, 0.),
                    (w, v - w),
                    (u - w, v - w),
                    (u - w, 0.),
                    (u, 0.),
                    (u, v),
                    (0., v),
                ]
            }
        }
        StairKind::Straight => vec![],
    };
    let mut plan_outline: Vec<Point> = local_outline.iter().map(|(uu, vv)| map(*uu, *vv)).collect();
    if crate::geometry::polygon_area(&plan_outline) < 0. {
        plan_outline.reverse();
    }
    let xmin = spec.start.x.min(spec.end.x);
    let xmax = spec.start.x.max(spec.end.x);
    let ymin = spec.start.y.min(spec.end.y);
    let ymax = spec.start.y.max(spec.end.y);
    let footprint = [
        Point::new(xmin, ymin),
        Point::new(xmax, ymin),
        Point::new(xmax, ymax),
        Point::new(xmin, ymax),
    ];
    Ok(StairGeometry {
        footprint,
        plan_outline,
        tread_lines,
        triangles,
        edges,
        handrails,
        section: vec![],
        section_triangles: vec![],
    })
}

pub fn generate(spec: &StairSpec, base: f64) -> Result<StairGeometry, &'static str> {
    spec.validate()?;
    if !base.is_finite() {
        return Err("base elevation must be finite");
    }
    crate::stair_geometry::snapshot(spec, base)
        .map(|g| g.source)
        .map_err(|_| "Invalid stair surface")
}
/// Compatibility display adapter over the shared stair snapshot.
pub fn clipped_geometry(
    spec: &StairSpec,
    base: f64,
    clip: Option<&[Point]>,
    range: Option<(f64, f64)>,
) -> Result<(crate::column::ColumnMesh, Vec<[DVec3; 2]>), String> {
    crate::stair_geometry::snapshot(spec, base)?
        .clipped(clip, range)
        .map(|g| (g.mesh, g.handrails))
}

/// Display geometry from the same stair section, optionally intersected with a marquee.
pub fn clip_source(
    spec: &StairSpec,
    base: f64,
    geometry: &StairGeometry,
    clip: Option<&[Point]>,
    z_range: Option<(f64, f64)>,
) -> Result<(crate::column::ColumnMesh, Vec<[DVec3; 2]>), String> {
    use crate::column::ColumnMesh;
    use geo::BooleanOps;
    if clip.is_none() && z_range.is_none() {
        return Ok((
            ColumnMesh {
                triangles: geometry.triangles.clone(),
                edges: geometry.edges.clone(),
            },
            geometry.handrails.to_vec(),
        ));
    }
    if spec.kind != StairKind::Straight {
        // Two-flight turn stairs are a general closed manifold, not a swept
        // straight section. Clip them with the shared solid half-space path.
        let source = crate::derived_geometry::SurfaceMesh {
            triangles: geometry.triangles.clone(),
            edges: geometry.edges.clone(),
        };
        let mut planes = Vec::new();
        if let Some(ring) = clip {
            let sign = crate::geometry::polygon_area(ring).signum();
            if sign == 0. {
                return Err("Stair clipping polygon has zero area".into());
            }
            for i in 0..ring.len() {
                let a = ring[i];
                let b = ring[(i + 1) % ring.len()];
                let c = ring[(i + 2) % ring.len()];
                if ((b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)) * sign < -1e-10 {
                    return Err("Concave stair marquee clipping is unsupported".into());
                }
                let normal = DVec3::new((b.y - a.y) * sign, -(b.x - a.x) * sign, 0.);
                planes.push(crate::cutaway::CuttingPlane::new(
                    i as u64 + 1,
                    normal.to_array(),
                    normal.dot(DVec3::new(a.x, a.y, 0.)),
                )?);
            }
        }
        if let Some((a, b)) = z_range {
            let (a, b) = (a.min(b), a.max(b));
            let id = planes.len() as u64 + 1;
            planes.push(crate::cutaway::CuttingPlane::new(id, [0., 0., -1.], -a)?);
            planes.push(crate::cutaway::CuttingPlane::new(id + 1, [0., 0., 1.], b)?);
        }
        let clipped = crate::cutaway_geometry::clip_mesh(&source, &planes, true)?;
        let mesh = clipped.surface_mesh();
        let mut rails = Vec::new();
        for &[a, b] in &geometry.handrails {
            rails.extend(clip_handrail_segment(a, b, clip, z_range));
        }
        return Ok((
            ColumnMesh {
                triangles: mesh.triangles,
                edges: mesh.edges,
            },
            rails,
        ));
    }
    let run = spec.start.distance(spec.end);
    let direction = DVec3::new(
        (spec.end.x - spec.start.x) / run,
        (spec.end.y - spec.start.y) / run,
        0.,
    );
    let across = DVec3::new(-direction.y, direction.x, 0.);
    let origin = DVec3::new(spec.start.x, spec.start.y, base + spec.bottom_offset);
    let at = |i: usize, width: f64| {
        origin
            + direction * geometry.section[i][0]
            + across * width
            + DVec3::Z * geometry.section[i][1]
    };
    let mut mesh = ColumnMesh::default();
    for &indices in &geometry.section_triangles {
        let [a, b, c] = indices;
        let center = (at(a, 0.)
            + at(b, 0.)
            + at(c, 0.)
            + at(a, spec.width)
            + at(b, spec.width)
            + at(c, spec.width))
            / 6.;
        let mut part = ColumnMesh::default();
        let mut hidden = Vec::new();
        let mut seams = Vec::new();
        let mut add = |mut t: [DVec3; 3], internal: bool| {
            if (t[1] - t[0])
                .cross(t[2] - t[0])
                .dot((t[0] + t[1] + t[2]) / 3. - center)
                < 0.
            {
                t.swap(1, 2);
            }
            part.triangles.push(t);
            hidden.push(internal);
        };
        add([at(a, 0.), at(b, 0.), at(c, 0.)], false);
        add(
            [at(a, spec.width), at(b, spec.width), at(c, spec.width)],
            false,
        );
        for j in 0..3 {
            let a = indices[j];
            let b = indices[(j + 1) % 3];
            let internal =
                (a + 1) % geometry.section.len() != b && (b + 1) % geometry.section.len() != a;
            let t = [at(a, 0.), at(b, 0.), at(b, spec.width)];
            add(t, internal);
            add([at(a, 0.), at(b, spec.width), at(a, spec.width)], internal);
            if internal {
                seams.push(t);
            } else {
                part.edges.extend([
                    [at(a, 0.), at(b, 0.)],
                    [at(a, spec.width), at(b, spec.width)],
                ]);
            }
        }
        // Only real section vertices produce cross-width edges, never diagonals.
        for i in indices {
            part.edges.push([at(i, 0.), at(i, spec.width)]);
        }
        let clipped = crate::column_clip::clip_convex_mesh(part, clip, z_range, &hidden, &seams)?;
        mesh.triangles.extend(clipped.triangles);
        mesh.edges.extend(clipped.edges);
    }
    let polygon = clip.map(|points| {
        geo::Polygon::new(
            geo::LineString::from(
                points
                    .iter()
                    .chain(points.first())
                    .map(|p| (f64::from(p.x), f64::from(p.y)))
                    .collect::<Vec<_>>(),
            ),
            vec![],
        )
    });
    let mut rails = Vec::new();
    for &[a, b] in &geometry.handrails {
        let input = geo::MultiLineString(vec![geo::LineString::from(vec![
            (f64::from(a.x), f64::from(a.y)),
            (f64::from(b.x), f64::from(b.y)),
        ])]);
        let segments = polygon
            .as_ref()
            .map_or(input.clone(), |p| p.clip(&input, false));
        let d = b - a;
        for segment in segments {
            for pair in segment.0.windows(2) {
                let parameter = |p: geo::Coord<f64>| {
                    (((p.x - f64::from(a.x)) * f64::from(d.x)
                        + (p.y - f64::from(a.y)) * f64::from(d.y))
                        / (f64::from(d.x).powi(2) + f64::from(d.y).powi(2)))
                        as f64
                };
                let t0 = parameter(pair[0]);
                let t1 = parameter(pair[1]);
                let mut lo = t0.min(t1).max(0.);
                let mut hi = t0.max(t1).min(1.);
                if let Some((z0, z1)) = z_range {
                    lo = lo.max((z0.min(z1) - a.z) / d.z);
                    hi = hi.min((z0.max(z1) - a.z) / d.z);
                }
                if hi > lo {
                    rails.push([a + d * lo, a + d * hi]);
                }
            }
        }
    }
    Ok((mesh, rails))
}

fn clip_handrail_segment(
    a: DVec3,
    b: DVec3,
    clip: Option<&[Point]>,
    z_range: Option<(f64, f64)>,
) -> Vec<[DVec3; 2]> {
    use geo::BooleanOps;
    let d = b - a;
    let len2 = d.x * d.x + d.y * d.y;
    let mut intervals: Vec<(f64, f64)> = vec![(0., 1.)];
    if let Some(points) = clip {
        if len2 > 1e-18 {
            let polygon = geo::Polygon::new(
                geo::LineString::from(
                    points
                        .iter()
                        .chain(points.first())
                        .map(|p| (f64::from(p.x), f64::from(p.y)))
                        .collect::<Vec<_>>(),
                ),
                vec![],
            );
            let input =
                geo::MultiLineString(vec![geo::LineString::from(vec![(a.x, a.y), (b.x, b.y)])]);
            let segments = polygon.clip(&input, false);
            intervals = segments
                .iter()
                .flat_map(|segment| {
                    segment.0.windows(2).map(|pair| {
                        let parameter =
                            |p: geo::Coord<f64>| ((p.x - a.x) * d.x + (p.y - a.y) * d.y) / len2;
                        let t0 = parameter(pair[0]);
                        let t1 = parameter(pair[1]);
                        (t0.min(t1).max(0.), t0.max(t1).min(1.))
                    })
                })
                .filter(|(lo, hi)| hi > lo)
                .collect();
        }
    }
    let mut out = Vec::new();
    for (mut lo, mut hi) in intervals {
        if let Some((z0, z1)) = z_range {
            let (zl, zh) = (z0.min(z1), z0.max(z1));
            if d.z.abs() <= 1e-12 {
                if a.z < zl || a.z > zh {
                    continue;
                }
            } else {
                let t0 = (zl - a.z) / d.z;
                let t1 = (zh - a.z) / d.z;
                lo = lo.max(t0.min(t1));
                hi = hi.min(t0.max(t1));
            }
        }
        if hi > lo {
            out.push([a + d * lo, a + d * hi]);
        }
    }
    out
}

fn triangulate(poly: &[[f64; 2]]) -> Option<Vec<[usize; 3]>> {
    if poly.len() < 3 {
        return None;
    }
    let area: f64 = (0..poly.len())
        .map(|i| {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    let orientation = area.signum();
    let mut remaining: Vec<usize> = (0..poly.len()).collect();
    let mut out = Vec::with_capacity(poly.len() - 2);
    let mut guard = poly.len() * poly.len();
    while remaining.len() > 3 && guard > 0 {
        guard -= 1;
        let mut found = false;
        for i in 0..remaining.len() {
            let prev = remaining[(i + remaining.len() - 1) % remaining.len()];
            let curr = remaining[i];
            let next = remaining[(i + 1) % remaining.len()];
            if cross(poly[prev], poly[curr], poly[next]) * orientation
                <= crate::precision::GeometryContext::TOPOLOGY.triangle_double_area_m2
            {
                continue;
            }
            if remaining.iter().copied().any(|p| {
                p != prev
                    && p != curr
                    && p != next
                    && point_in_triangle(poly[p], poly[prev], poly[curr], poly[next])
            }) {
                continue;
            }
            out.push([prev, curr, next]);
            remaining.remove(i);
            found = true;
            break;
        }
        if !found {
            return None;
        }
    }
    if remaining.len() == 3 {
        out.push([remaining[0], remaining[1], remaining[2]]);
    }
    Some(out)
}

fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_triangle(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let ab = cross(a, b, p);
    let bc = cross(b, c, p);
    let ca = cross(c, a, p);
    let epsilon = crate::precision::GeometryContext::TOPOLOGY.triangle_double_area_m2;
    (ab >= -epsilon && bc >= -epsilon && ca >= -epsilon)
        || (ab <= epsilon && bc <= epsilon && ca <= epsilon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_closed_stair_geometry_and_plan_lines() {
        let spec = StairSpec::default();
        let geometry = generate(&spec, 0.0).unwrap();
        assert_eq!(geometry.tread_lines.len(), 18);
        assert_eq!(geometry.handrails.len(), 2);
        assert_eq!(geometry.footprint.len(), 4);
        assert!(geometry.triangles.len() > 100);
        assert!(geometry.triangles.iter().flatten().all(|p| p.is_finite()));
        let soffit_drop = spec.slab_thickness
            * spec.end.distance(spec.start).hypot(spec.total_rise)
            / spec.end.distance(spec.start);
        assert!((geometry.section.last().unwrap()[1] - (3.2 - soffit_drop)).abs() < 1e-5);
    }

    #[test]
    fn stair_follows_rotated_run_and_checks_bad_inputs() {
        let mut spec = StairSpec {
            end: Point::new(0.0, 4.8),
            ..Default::default()
        };
        let geometry = generate(&spec, 2.5).unwrap();
        assert!((geometry.footprint[1].x).abs() < 1e-5);
        assert!((geometry.footprint[1].y - 4.8).abs() < 1e-5);
        let soffit_drop = spec.slab_thickness
            * spec.end.distance(spec.start).hypot(spec.total_rise)
            / spec.end.distance(spec.start);
        assert!(
            geometry
                .triangles
                .iter()
                .flatten()
                .all(|p| p.z >= 2.5 - soffit_drop - 1e-5)
        );
        spec.risers = 1;
        assert!(generate(&spec, 0.0).is_err());
    }
}

//! Native ramp solids. A straight ramp is one continuous sloped slab with
//! optional integral side guard walls. A U/L switchback ramp is two flights
//! joined by a seamless half-platform (landing) at half rise, with a true U/L
//! plan outline. All dimensions are project metres.
use crate::model::Point;
use glam::DVec3;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RampKind {
    #[default]
    Straight,
    UTurn,
    LTurn,
}

impl RampKind {
    pub fn is_straight(&self) -> bool {
        matches!(self, Self::Straight)
    }
}

fn serde_kind_is_straight(kind: &RampKind) -> bool {
    kind.is_straight()
}

/// `start`/`end` are the two centreline points at the slab's top run ends.
/// `bottom_offset` is relative to the owning story elevation. The underside at
/// `start` sits exactly at that base, and the top face at `end` sits at
/// `base + total_rise`; `total_rise == 0` is a horizontal platform whose top
/// remains one slab thickness above the base. Positive rise must be at least
/// `slab_thickness` so the top surface is non-decreasing.
///
/// `kind` selects a straight flight (default, and the historic field set) or a
/// two-flight U/L switchback. Turn variants add a seamless flat half-platform
/// at half rise and use a real U/L plan footprint instead of the bounding
/// rectangle. Straight ramps keep the historic serialisation byte-identical.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RampSpec {
    pub start: Point,
    pub end: Point,
    pub width: f64,
    pub bottom_offset: f64,
    pub total_rise: f64,
    pub slab_thickness: f64,
    pub side_wall_height: f64,
    pub side_wall_thickness: f64,
    #[serde(default, skip_serializing_if = "serde_kind_is_straight")]
    pub kind: RampKind,
    /// Half-platform depth along the flight axis at the turn. Missing means
    /// `width`. Only turn ramps use it; straight ramps keep the historic bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landing_depth: Option<f64>,
}

impl Default for RampSpec {
    fn default() -> Self {
        Self {
            start: Point::new(0., 0.),
            end: Point::new(4.8, 0.),
            width: 1.2,
            bottom_offset: 0.,
            total_rise: 1.2,
            slab_thickness: 0.18,
            side_wall_height: 0.,
            side_wall_thickness: 0.10,
            kind: RampKind::Straight,
            landing_depth: None,
        }
    }
}

impl RampSpec {
    pub fn run_m(&self) -> f64 {
        self.start.distance(self.end)
    }
    /// Absolute local extents `(along world X, along world Y)`. Turn ramps are
    /// built inside this axis-aligned bounding rectangle.
    pub fn turn_extents(&self) -> (f64, f64) {
        (
            (self.end.x - self.start.x).abs(),
            (self.end.y - self.start.y).abs(),
        )
    }
    /// Depth of the flat half-platform along the flight axis at the turn.
    pub fn landing_depth_m(&self) -> f64 {
        self.landing_depth.unwrap_or(self.width)
    }
    pub fn plan_area_m2(&self) -> f64 {
        match self.kind {
            RampKind::Straight => (self.run_m() * self.width).max(0.),
            RampKind::LTurn => {
                let (u, v) = self.turn_extents();
                self.width * (u + v - self.width)
            }
            RampKind::UTurn => {
                let (u, v) = self.turn_extents();
                let d = self.landing_depth_m();
                let l1 = v - d;
                2. * self.width * l1 + u * d
            }
        }
    }
    /// Exact vertical-extrusion material volume. Slab thickness is vertical.
    /// For a turn ramp the slab body encloses `plan_area * slab_thickness`
    /// because the top surface is the bottom surface lifted by one constant
    /// vertical slab thickness over the footprint.
    pub fn material_volume_m3(&self) -> f64 {
        if self.kind != RampKind::Straight {
            return self.plan_area_m2() * self.slab_thickness;
        }
        let slab = self.width * self.slab_thickness;
        let walls = if self.side_wall_height > 0. {
            2. * self.side_wall_thickness * self.side_wall_height
        } else {
            0.
        };
        self.run_m() * (slab + walls)
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.kind != RampKind::Straight {
            return self.validate_turn();
        }
        let run = self.run_m();
        if !self.start.finite()
            || !self.end.finite()
            || !run.is_finite()
            || !crate::precision::length_meets_minimum(
                run,
                0.30,
                self.start
                    .x
                    .abs()
                    .max(self.start.y.abs())
                    .max(self.end.x.abs())
                    .max(self.end.y.abs()),
            )
        {
            return Err("ramp run must be at least 0.30 m and have finite endpoints".into());
        }
        if !self.width.is_finite() || !(0.30..=20.0).contains(&self.width) {
            return Err("ramp width must be between 0.30 m and 20.00 m".into());
        }
        if !self.bottom_offset.is_finite() || !(-100.0..=100.0).contains(&self.bottom_offset) {
            return Err("ramp bottom_offset must be finite and within -100..=100 m".into());
        }
        if !self.total_rise.is_finite() || !(0.0..=100.0).contains(&self.total_rise) {
            return Err("ramp total_rise must be finite and within 0..=100 m".into());
        }
        if !self.slab_thickness.is_finite() || !(0.02..=2.0).contains(&self.slab_thickness) {
            return Err("ramp slab_thickness must be between 0.02 m and 2.00 m".into());
        }
        if self.total_rise > 0.0 && self.total_rise + 1e-9 < self.slab_thickness {
            return Err("positive ramp total_rise must be at least slab_thickness".into());
        }
        if !self.side_wall_height.is_finite() || !(0.0..=5.0).contains(&self.side_wall_height) {
            return Err("ramp side_wall_height must be finite and within 0..=5 m".into());
        }
        if !self.side_wall_thickness.is_finite()
            || !(0.01..=1.0).contains(&self.side_wall_thickness)
        {
            return Err("ramp side_wall_thickness must be between 0.01 m and 1.00 m".into());
        }
        if self.side_wall_height > 0. && 2. * self.side_wall_thickness >= self.width {
            return Err("ramp side walls leave no clear walking width".into());
        }
        Ok(())
    }

    fn validate_turn(&self) -> Result<(), String> {
        if !self.start.finite() || !self.end.finite() {
            return Err("turn ramp endpoints must be finite".into());
        }
        if !self.width.is_finite() || !(0.30..=20.0).contains(&self.width) {
            return Err("ramp width must be between 0.30 m and 20.00 m".into());
        }
        if !self.bottom_offset.is_finite() || !(-100.0..=100.0).contains(&self.bottom_offset) {
            return Err("ramp bottom_offset must be finite and within -100..=100 m".into());
        }
        if !self.total_rise.is_finite() || !(0.0..=100.0).contains(&self.total_rise) {
            return Err("ramp total_rise must be finite and within 0..=100 m".into());
        }
        if !self.slab_thickness.is_finite() || !(0.02..=2.0).contains(&self.slab_thickness) {
            return Err("ramp slab_thickness must be between 0.02 m and 2.00 m".into());
        }
        if self.total_rise > 0.0 && self.total_rise + 1e-9 < self.slab_thickness {
            return Err("positive ramp total_rise must be at least slab_thickness".into());
        }
        if let Some(depth) = self.landing_depth
            && (!depth.is_finite() || !(0.30..=20.0).contains(&depth))
        {
            return Err("ramp landing_depth must be finite and within 0.30..=20.00 m".into());
        }
        // A turn ramp is a single slab body; integral guard walls are only
        // modelled for straight flights in this slice. Turn ramps instead take
        // a native Railing for guard rails (documented limitation).
        if self.side_wall_height != 0. {
            return Err(
                "U/L turn ramps do not support integral side walls; set side_wall_height to 0 and add a native Railing"
                    .into(),
            );
        }
        let (u, v) = self.turn_extents();
        let w = self.width;
        let d = self.landing_depth_m();
        let margin = 0.30;
        match self.kind {
            RampKind::LTurn => {
                if u <= w + 1e-9 || v <= w + 1e-9 {
                    return Err(
                        "L-turn ramp needs an extent greater than width on both axes".into(),
                    );
                }
                if v - w < margin {
                    return Err("L-turn flight needs a run of at least 0.30 m".into());
                }
                if d + 1e-9 < w {
                    return Err("L-turn landing_depth must be at least the ramp width".into());
                }
                if u - d < margin {
                    return Err(
                        "L-turn landing_depth leaves less than 0.30 m of first-flight run".into(),
                    );
                }
            }
            RampKind::UTurn => {
                // A U-turn allows two flights to sit flush: u == 2*width is the
                // tight double-run (no clear gap) and is valid.
                if u + 1e-9 < 2. * w {
                    return Err(
                        "U-turn ramp needs a cross extent of at least 2*width for both flights"
                            .into(),
                    );
                }
                if v - d < margin {
                    return Err("U-turn landing_depth leaves less than 0.30 m of flight run".into());
                }
            }
            RampKind::Straight => {}
        }
        Ok(())
    }
}

/// The generated source geometry is a single positive-volume closed shell.
#[derive(Clone, Debug, PartialEq)]
pub struct RampGeometry {
    /// CCW axis-aligned plan bounding box of the ramp.
    pub footprint: [Point; 4],
    /// Real plan boundary: identical to `footprint` for a straight ramp and a
    /// true U/L outline for turn ramps (never the bounding rectangle). Always
    /// counter-clockwise.
    pub plan_outline: Vec<Point>,
    /// Full-width outline plus (when rising) slope-direction arrow strokes.
    pub plan_paths: Vec<Vec<Point>>,
    /// Closed manifold mesh in project coordinates.
    pub triangles: Vec<[DVec3; 3]>,
    /// Architectural edges only, never triangulation diagonals.
    pub edges: Vec<[DVec3; 2]>,
    /// True if a slope-direction arrow was authored for a rising ramp.
    pub has_slope_arrow: bool,
    /// Longitudinal slab-side profile `[along, z]`, relative to base=0. Empty
    /// for turn ramps, whose body is a clipped general manifold instead of a
    /// straight section sweep.
    pub section: Vec<[f64; 2]>,
}

fn cross_section(spec: &RampSpec) -> Vec<[f64; 2]> {
    let half = spec.width * 0.5;
    let top = spec.slab_thickness;
    let bottom = 0.0;
    if spec.side_wall_height > 0.0 {
        let a = spec.side_wall_thickness;
        let h = spec.side_wall_height;
        vec![
            [-half, bottom],
            [half, bottom],
            [half, top + h],
            [half - a, top + h],
            [half - a, top],
            [-half + a, top],
            [-half + a, top + h],
            [-half, top + h],
        ]
    } else {
        vec![[-half, bottom], [half, bottom], [half, top], [-half, top]]
    }
}

fn triangulate(poly: &[[f64; 2]]) -> Option<Vec<[usize; 3]>> {
    if poly.len() < 3 {
        return None;
    }
    let orientation: f64 = (0..poly.len())
        .map(|i| {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        .signum();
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

pub fn generate_source(spec: &RampSpec, base: f64) -> Result<RampGeometry, String> {
    spec.validate()?;
    if !base.is_finite() {
        return Err("ramp base elevation must be finite".into());
    }
    if spec.kind != RampKind::Straight {
        return generate_turn_source(spec, base);
    }
    let run = spec.run_m();
    let ux = (spec.end.x - spec.start.x) / run;
    let uy = (spec.end.y - spec.start.y) / run;
    let nx = -uy;
    let ny = ux;
    let at = |along: f64, across: f64, z: f64| {
        DVec3::new(
            spec.start.x + ux * along + nx * across,
            spec.start.y + uy * along + ny * across,
            z,
        )
    };
    let base_z = base + spec.bottom_offset;
    let top0 = base_z + spec.slab_thickness;
    let top1 = if spec.total_rise > 0.0 {
        base_z + spec.total_rise
    } else {
        top0
    };
    let delta = top1 - top0;
    let section2d = cross_section(spec);
    let cap_triangles = triangulate(&section2d).ok_or("could not triangulate ramp section")?;
    let ring0: Vec<DVec3> = section2d
        .iter()
        .map(|[across, z]| at(0., *across, base_z + z))
        .collect();
    let ring1: Vec<DVec3> = section2d
        .iter()
        .map(|[across, z]| at(run, *across, base_z + z + delta))
        .collect();
    let n = section2d.len();
    let mut triangles = Vec::new();
    let mut edges = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.extend([
            [ring0[i], ring0[j], ring1[j]],
            [ring0[i], ring1[j], ring1[i]],
        ]);
        edges.extend([
            [ring0[i], ring0[j]],
            [ring1[i], ring1[j]],
            [ring0[i], ring1[i]],
        ]);
    }
    for &[i, j, k] in &cap_triangles {
        triangles.push([ring0[i], ring0[k], ring0[j]]);
        triangles.push([ring1[i], ring1[j], ring1[k]]);
    }
    let corners = |along: f64| {
        let half = spec.width * 0.5;
        [
            Point::new(
                spec.start.x + ux * along + nx * -half,
                spec.start.y + uy * along + ny * -half,
            ),
            Point::new(
                spec.start.x + ux * along + nx * half,
                spec.start.y + uy * along + ny * half,
            ),
        ]
    };
    let [s_left, s_right] = corners(0.);
    let [e_left, e_right] = corners(run);
    let footprint = [s_left, e_left, e_right, s_right];
    let mut plan_paths = vec![footprint.to_vec()];
    let mut has_slope_arrow = false;
    if spec.total_rise > 0.0 {
        has_slope_arrow = true;
        let center = |along: f64| Point::new(spec.start.x + ux * along, spec.start.y + uy * along);
        let tail = center(run * 0.18);
        let head = center(run * 0.82);
        let head_len = (run * 0.10).min(spec.width * 0.35).max(0.12);
        let head_half = head_len * 0.38;
        let base = center(run * 0.82 - head_len);
        let left = Point::new(base.x + nx * head_half, base.y + ny * head_half);
        let right = Point::new(base.x - nx * head_half, base.y - ny * head_half);
        plan_paths.push(vec![tail, head]);
        plan_paths.push(vec![left, head, right]);
    }
    let section = vec![
        [0., 0.],
        [run, delta],
        [run, delta + spec.slab_thickness],
        [0., spec.slab_thickness],
    ];
    Ok(RampGeometry {
        footprint,
        plan_outline: footprint.to_vec(),
        plan_paths,
        triangles,
        edges,
        has_slope_arrow,
        section,
    })
}

struct TurnCell {
    u0: f64,
    u1: f64,
    v0: f64,
    v1: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum TurnRegion {
    Flight1,
    Flight2,
    Landing,
}

/// Build a two-flight U/L switchback ramp as one closed manifold slab body.
///
/// The slab keeps a constant vertical thickness between a continuous top
/// surface and a bottom surface one slab below it. Flight one rises from the
/// start, a flat seamless half-platform holds half rise at the turn, and flight
/// two rises to the end. The plan outline is the real U/L polygon (a plain
/// rectangle for a flush tight double-run). Volume is exactly
/// `plan_area * slab_thickness`.
fn generate_turn_source(spec: &RampSpec, base: f64) -> Result<RampGeometry, String> {
    let (u, v) = spec.turn_extents();
    let w = spec.width;
    let slab = spec.slab_thickness;
    let total = spec.total_rise;
    let d = spec.landing_depth_m();
    // Half-platform top (relative to the ramp base) sits at half the rise that
    // remains above the start slab face, keeping both flights equal in rise.
    let mid_top = if total > slab {
        (slab + total) * 0.5
    } else {
        slab
    };
    let base_z = base + spec.bottom_offset;
    // Flight run lengths along the appropriate axis (U: v; L: u then v).
    let (l1, l2) = match spec.kind {
        RampKind::UTurn => (v - d, 0.0),
        RampKind::LTurn => (u - d, v - w),
        RampKind::Straight => return Err("straight ramp has no turn source".into()),
    };

    // Region-specific top height profile (`rel z`, one slab face upwards).
    let region_top = |region: TurnRegion, uu: f64, vv: f64| -> f64 {
        match region {
            TurnRegion::Landing => mid_top,
            TurnRegion::Flight1 => {
                let frac = match spec.kind {
                    RampKind::UTurn => {
                        if l1 > 1e-12 {
                            (vv / l1).clamp(0., 1.)
                        } else {
                            1.
                        }
                    }
                    RampKind::LTurn => {
                        if l1 > 1e-12 {
                            (uu / l1).clamp(0., 1.)
                        } else {
                            1.
                        }
                    }
                    RampKind::Straight => 0.,
                };
                slab + (mid_top - slab) * frac
            }
            TurnRegion::Flight2 => {
                let frac = match spec.kind {
                    RampKind::UTurn => {
                        if l1 > 1e-12 {
                            ((l1 - vv) / l1).clamp(0., 1.)
                        } else {
                            0.
                        }
                    }
                    RampKind::LTurn => {
                        if l2 > 1e-12 {
                            ((vv - w) / l2).clamp(0., 1.)
                        } else {
                            0.
                        }
                    }
                    RampKind::Straight => 0.,
                };
                mid_top + (total - mid_top) * frac
            }
        }
    };

    // Rectangular cells that tile the true footprint, tagged by region so a
    // flush double-run keeps two distinct facing faces rather than one merged
    // seam. The clean plan outline is reported separately below.
    let mut cells: Vec<(TurnCell, TurnRegion)> = Vec::new();
    let tight_u = u - 2. * w <= 1e-9;
    let outline_local: Vec<(f64, f64)> = match spec.kind {
        RampKind::UTurn => {
            cells.push((
                TurnCell {
                    u0: 0.,
                    u1: w,
                    v0: 0.,
                    v1: l1,
                },
                TurnRegion::Flight1,
            ));
            cells.push((
                TurnCell {
                    u0: u - w,
                    u1: u,
                    v0: 0.,
                    v1: l1,
                },
                TurnRegion::Flight2,
            ));
            cells.push((
                TurnCell {
                    u0: 0.,
                    u1: w,
                    v0: l1,
                    v1: v,
                },
                TurnRegion::Landing,
            ));
            cells.push((
                TurnCell {
                    u0: u - w,
                    u1: u,
                    v0: l1,
                    v1: v,
                },
                TurnRegion::Landing,
            ));
            if !tight_u {
                cells.push((
                    TurnCell {
                        u0: w,
                        u1: u - w,
                        v0: l1,
                        v1: v,
                    },
                    TurnRegion::Landing,
                ));
                vec![
                    (0., 0.),
                    (w, 0.),
                    (w, l1),
                    (u - w, l1),
                    (u - w, 0.),
                    (u, 0.),
                    (u, v),
                    (0., v),
                ]
            } else {
                // Flush double-run: the two flights fill the whole rectangle.
                vec![(0., 0.), (u, 0.), (u, v), (0., v)]
            }
        }
        RampKind::LTurn => {
            cells.push((
                TurnCell {
                    u0: 0.,
                    u1: l1,
                    v0: 0.,
                    v1: w,
                },
                TurnRegion::Flight1,
            ));
            if l1 < u - w - 1e-9 {
                cells.push((
                    TurnCell {
                        u0: l1,
                        u1: u - w,
                        v0: 0.,
                        v1: w,
                    },
                    TurnRegion::Landing,
                ));
            }
            cells.push((
                TurnCell {
                    u0: u - w,
                    u1: u,
                    v0: 0.,
                    v1: w,
                },
                TurnRegion::Landing,
            ));
            if v - w > 1e-9 {
                cells.push((
                    TurnCell {
                        u0: u - w,
                        u1: u,
                        v0: w,
                        v1: v,
                    },
                    TurnRegion::Flight2,
                ));
            }
            vec![(0., 0.), (u, 0.), (u, v), (u - w, v), (u - w, w), (0., w)]
        }
        RampKind::Straight => unreachable!(),
    };

    // Assemble local triangles `(u, v, z_rel)` with outward winding, recording
    // every rectangular cell side so interior seams are recognised in 3D.
    struct CellSide {
        p: (f64, f64),
        q: (f64, f64),
        tp: f64,
        tq: f64,
    }
    let mut local_tris: Vec<[(f64, f64, f64); 3]> = Vec::new();
    let mut sides: Vec<CellSide> = Vec::new();
    for (cell, region) in &cells {
        let c = [
            (cell.u0, cell.v0),
            (cell.u1, cell.v0),
            (cell.u1, cell.v1),
            (cell.u0, cell.v1),
        ];
        let h = [
            region_top(*region, c[0].0, c[0].1),
            region_top(*region, c[1].0, c[1].1),
            region_top(*region, c[2].0, c[2].1),
            region_top(*region, c[3].0, c[3].1),
        ];
        // Top surface, +Z normal.
        local_tris.push([
            (c[0].0, c[0].1, h[0]),
            (c[1].0, c[1].1, h[1]),
            (c[2].0, c[2].1, h[2]),
        ]);
        local_tris.push([
            (c[0].0, c[0].1, h[0]),
            (c[2].0, c[2].1, h[2]),
            (c[3].0, c[3].1, h[3]),
        ]);
        // Bottom surface one slab below, -Z normal (reverse winding).
        local_tris.push([
            (c[0].0, c[0].1, h[0] - slab),
            (c[2].0, c[2].1, h[2] - slab),
            (c[1].0, c[1].1, h[1] - slab),
        ]);
        local_tris.push([
            (c[0].0, c[0].1, h[0] - slab),
            (c[3].0, c[3].1, h[3] - slab),
            (c[2].0, c[2].1, h[2] - slab),
        ]);
        for i in 0..4 {
            let j = (i + 1) % 4;
            sides.push(CellSide {
                p: c[i],
                q: c[j],
                tp: h[i],
                tq: h[j],
            });
        }
    }
    // A side is interior (no skirt) only when another cell shares the exact
    // reversed XY edge with matching top heights at both endpoints. Flush
    // double-runs (differing heights across the same XY line) therefore keep
    // two exposed facing faces and stay watertight.
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-9;
    let same_pt = |p: (f64, f64), q: (f64, f64)| near(p.0, q.0) && near(p.1, q.1);
    let is_interior = |idx: usize| -> bool {
        let s = &sides[idx];
        sides.iter().enumerate().any(|(j, t)| {
            j != idx
                && same_pt(s.q, t.p)
                && same_pt(s.p, t.q)
                && near(s.tp, t.tq)
                && near(s.tq, t.tp)
        })
    };
    for (idx, s) in sides.iter().enumerate() {
        if is_interior(idx) {
            continue;
        }
        let bp = (s.p.0, s.p.1, s.tp - slab);
        let bq = (s.q.0, s.q.1, s.tq - slab);
        let tq = (s.q.0, s.q.1, s.tq);
        let tp = (s.p.0, s.p.1, s.tp);
        local_tris.push([bp, bq, tq]);
        local_tris.push([bp, tq, tp]);
    }

    // Map local cells to world coordinates. Mirroring flips triangle winding,
    // so swap two vertices whenever the local frame is left-handed.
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
    let flip = sx * sy < 0.;
    let map3 = |p: (f64, f64, f64)| -> DVec3 {
        DVec3::new(
            spec.start.x + sx * p.0,
            spec.start.y + sy * p.1,
            base_z + p.2,
        )
    };
    let map_pt =
        |uu: f64, vv: f64| -> Point { Point::new(spec.start.x + sx * uu, spec.start.y + sy * vv) };
    let mut triangles: Vec<[DVec3; 3]> = Vec::with_capacity(local_tris.len());
    for tri in local_tris {
        let mut t = [map3(tri[0]), map3(tri[1]), map3(tri[2])];
        if flip {
            t.swap(1, 2);
        }
        triangles.push(t);
    }
    let edges = crate::gsm::instance::feature_edges(&triangles);

    let mut plan_outline: Vec<Point> = outline_local
        .iter()
        .map(|(uu, vv)| map_pt(*uu, *vv))
        .collect();
    let signed: f64 = (0..plan_outline.len())
        .map(|i| {
            let a = plan_outline[i];
            let b = plan_outline[(i + 1) % plan_outline.len()];
            a.x * b.y - b.x * a.y
        })
        .sum();
    if signed < 0. {
        plan_outline.reverse();
    }

    // Display paths: true outline, half-platform splitting line(s), the tight
    // double-run centre divider, then one clean slope arrow per flight.
    let mut plan_paths: Vec<Vec<Point>> = vec![plan_outline.clone()];
    match spec.kind {
        RampKind::UTurn => {
            plan_paths.push(vec![map_pt(0., l1), map_pt(u, l1)]);
            if tight_u {
                plan_paths.push(vec![map_pt(w, 0.), map_pt(w, l1)]);
            }
        }
        RampKind::LTurn => {
            plan_paths.push(vec![map_pt(l1, 0.), map_pt(l1, w)]);
            plan_paths.push(vec![map_pt(l1, w), map_pt(u, w)]);
        }
        RampKind::Straight => {}
    }
    let has_slope_arrow = total > 0.;
    if has_slope_arrow {
        let mut arrows: Vec<(Point, Point)> = Vec::new();
        match spec.kind {
            RampKind::UTurn => {
                let left = w * 0.5;
                let right = u - w * 0.5;
                arrows.push((map_pt(left, l1 * 0.18), map_pt(left, l1 * 0.82)));
                arrows.push((map_pt(right, l1 * 0.82), map_pt(right, l1 * 0.18)));
            }
            RampKind::LTurn => {
                let mid = w * 0.5;
                let right = u - w * 0.5;
                arrows.push((map_pt(l1 * 0.18, mid), map_pt(l1 * 0.82, mid)));
                arrows.push((map_pt(right, w + l2 * 0.18), map_pt(right, w + l2 * 0.82)));
            }
            RampKind::Straight => {}
        }
        for (tail, head) in arrows {
            push_slope_arrow(&mut plan_paths, tail, head, w);
        }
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
    Ok(RampGeometry {
        footprint,
        plan_outline,
        plan_paths,
        triangles,
        edges,
        has_slope_arrow,
        section: vec![],
    })
}

fn push_slope_arrow(paths: &mut Vec<Vec<Point>>, tail: Point, head: Point, width: f64) {
    let dx = head.x - tail.x;
    let dy = head.y - tail.y;
    let len = dx.hypot(dy);
    if !len.is_finite() || len < 1e-6 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let head_len = (len * 0.22).min(width * 0.35).max(0.08);
    let head_half = head_len * 0.42;
    let base = Point::new(head.x - ux * head_len, head.y - uy * head_len);
    let left = Point::new(base.x - uy * head_half, base.y + ux * head_half);
    let right = Point::new(base.x + uy * head_half, base.y - ux * head_half);
    paths.push(vec![tail, head]);
    paths.push(vec![left, head, right]);
}

pub fn generate(spec: &RampSpec, base: f64) -> Result<RampGeometry, String> {
    let g = generate_source(spec, base)?;
    crate::derived_geometry::inspect_closed_surface(&g.triangles)?;
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_starts_on_base_and_ends_at_rise_without_penetration() {
        let mut spec = RampSpec::default();
        spec.total_rise = 1.2;
        spec.bottom_offset = 0.25;
        let g = generate_source(&spec, 3.2).unwrap();
        let min_z = g
            .triangles
            .iter()
            .flatten()
            .map(|p| p.z)
            .fold(f64::INFINITY, f64::min);
        let max_z = g
            .triangles
            .iter()
            .flatten()
            .map(|p| p.z)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (min_z - 3.45).abs() < 1e-9,
            "no penetration below start base: {min_z}"
        );
        assert!((max_z - 4.65).abs() < 1e-9, "end top = base+rise: {max_z}");
        assert!(g.has_slope_arrow);
        crate::derived_geometry::inspect_closed_surface(&g.triangles).unwrap();
    }

    #[test]
    fn side_walls_and_horizontal_platform_are_closed() {
        let mut spec = RampSpec::default();
        spec.total_rise = 0.0;
        spec.side_wall_height = 0.9;
        spec.side_wall_thickness = 0.12;
        let g = generate_source(&spec, 0.0).unwrap();
        assert!(!g.has_slope_arrow);
        assert!(g.triangles.len() > 20);
        let m = crate::derived_geometry::inspect_closed_surface(&g.triangles).unwrap();
        assert!((m.signed_volume_m3 - spec.material_volume_m3()).abs() < 1e-8);
    }

    #[test]
    fn straight_ramp_keeps_historic_field_set() {
        let spec = RampSpec::default();
        let value = serde_json::to_value(&spec).unwrap();
        assert!(
            value.get("kind").is_none(),
            "straight ramp must not serialise the turn kind: {value}"
        );
        let legacy: RampSpec = serde_json::from_value(serde_json::json!({
            "start":{"x":0.0,"y":0.0},"end":{"x":4.8,"y":0.0},"width":1.2,
            "bottom_offset":0.0,"total_rise":1.2,"slab_thickness":0.18,
            "side_wall_height":0.0,"side_wall_thickness":0.1
        }))
        .unwrap();
        assert_eq!(legacy.kind, RampKind::Straight);
    }

    #[test]
    fn turn_ramps_are_closed_and_volume_matches_plan() {
        let cases = [
            (
                RampKind::UTurn,
                RampSpec {
                    start: Point::new(0., 0.),
                    end: Point::new(4.0, 6.0),
                    width: 1.3,
                    bottom_offset: 0.,
                    total_rise: 3.0,
                    slab_thickness: 0.18,
                    side_wall_height: 0.,
                    side_wall_thickness: 0.1,
                    kind: RampKind::UTurn,
                    landing_depth: None,
                },
            ),
            (
                RampKind::LTurn,
                RampSpec {
                    start: Point::new(0., 0.),
                    end: Point::new(6.0, 4.0),
                    width: 1.3,
                    bottom_offset: 0.,
                    total_rise: 2.6,
                    slab_thickness: 0.18,
                    side_wall_height: 0.,
                    side_wall_thickness: 0.1,
                    kind: RampKind::LTurn,
                    landing_depth: None,
                },
            ),
        ];
        for (kind, spec) in cases {
            spec.validate().unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            let g = generate(&spec, 0.0).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert!(g.has_slope_arrow, "{kind:?}: rising ramp arrow");
            assert!(
                g.plan_outline.len() >= 6,
                "{kind:?}: true U/L outline expected, got {}",
                g.plan_outline.len()
            );
            let metrics = crate::derived_geometry::inspect_closed_surface(&g.triangles)
                .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert!(
                (metrics.signed_volume_m3 - spec.material_volume_m3()).abs() < 1e-8,
                "{kind:?}: volume {} vs {}",
                metrics.signed_volume_m3,
                spec.material_volume_m3()
            );
            let p = g.footprint;
            let plan_area = ((p[1].x - p[0].x) * (p[3].y - p[0].y)).abs();
            assert!(plan_area > 0., "{kind:?}: non-degenerate bounding box");
        }
    }

    #[test]
    fn turn_ramps_reject_side_walls_and_narrow_extents() {
        let mut spec = RampSpec {
            start: Point::new(0., 0.),
            end: Point::new(4.0, 6.0),
            kind: RampKind::UTurn,
            ..Default::default()
        };
        spec.width = 1.3;
        spec.side_wall_height = 0.8;
        assert!(spec.validate().is_err(), "turn ramps reject integral walls");
        spec.side_wall_height = 0.;
        // A flush double-run (u == 2*width) is valid.
        spec.end = Point::new(2.6, 6.0);
        assert!(spec.validate().is_ok(), "flush U-turn double-run is valid");
        // Narrower than two flights is invalid.
        spec.end = Point::new(2.5, 6.0);
        assert!(
            spec.validate().is_err(),
            "U-turn narrower than 2*width is invalid"
        );
    }

    #[test]
    fn tight_u_turn_flush_double_run_is_closed_rectangle() {
        let spec = RampSpec {
            start: Point::new(0., 0.),
            end: Point::new(2.6, 6.0),
            width: 1.3,
            bottom_offset: 0.,
            total_rise: 3.0,
            slab_thickness: 0.18,
            side_wall_height: 0.,
            side_wall_thickness: 0.1,
            kind: RampKind::UTurn,
            landing_depth: None,
        };
        spec.validate().unwrap();
        let g = generate(&spec, 0.0).unwrap();
        assert_eq!(g.plan_outline.len(), 4, "tight U reports a plain rectangle");
        let m = crate::derived_geometry::inspect_closed_surface(&g.triangles).unwrap();
        assert!((m.signed_volume_m3 - spec.material_volume_m3()).abs() < 1e-8);
        // Outline + landing split + centre divider + two slope arrows.
        assert!(g.plan_paths.len() >= 4, "divider and arrows present");
    }

    #[test]
    fn landing_depth_resizes_the_half_platform() {
        let base = RampSpec {
            start: Point::new(0., 0.),
            end: Point::new(4.0, 6.0),
            width: 1.3,
            bottom_offset: 0.,
            total_rise: 3.0,
            slab_thickness: 0.18,
            side_wall_height: 0.,
            side_wall_thickness: 0.1,
            kind: RampKind::UTurn,
            landing_depth: None,
        };
        let shallow = RampSpec {
            landing_depth: Some(1.8),
            ..base.clone()
        };
        assert!(base.plan_area_m2() < shallow.plan_area_m2());
        assert!(shallow.validate().is_ok());
        let g = generate(&shallow, 0.0).unwrap();
        let m = crate::derived_geometry::inspect_closed_surface(&g.triangles).unwrap();
        assert!((m.signed_volume_m3 - shallow.material_volume_m3()).abs() < 1e-8);
    }
}

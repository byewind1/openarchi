//! Native straight ramp solid: one continuous sloped slab with optional
//! integral side guard walls. All dimensions are project metres.
use crate::model::Point;
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// `start`/`end` are the two centreline points at the slab's top run ends.
/// `bottom_offset` is relative to the owning story elevation. The underside at
/// `start` sits exactly at that base, and the top face at `end` sits at
/// `base + total_rise`; `total_rise == 0` is a horizontal platform whose top
/// remains one slab thickness above the base. Positive rise must be at least
/// `slab_thickness` so the top surface is non-decreasing.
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
        }
    }
}

impl RampSpec {
    pub fn run_m(&self) -> f64 {
        self.start.distance(self.end)
    }
    pub fn plan_area_m2(&self) -> f64 {
        self.run_m() * self.width
    }
    /// Exact vertical-extrusion material volume. Slab thickness is vertical.
    pub fn material_volume_m3(&self) -> f64 {
        let slab = self.width * self.slab_thickness;
        let walls = if self.side_wall_height > 0. {
            2. * self.side_wall_thickness * self.side_wall_height
        } else {
            0.
        };
        self.run_m() * (slab + walls)
    }
    pub fn validate(&self) -> Result<(), String> {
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
}

/// The generated source geometry is a single positive-volume closed shell.
#[derive(Clone, Debug, PartialEq)]
pub struct RampGeometry {
    /// CCW plan footprint of the full ramp width (including side-wall strips).
    pub footprint: [Point; 4],
    /// Full-width outline plus (when rising) slope-direction arrow strokes.
    pub plan_paths: Vec<Vec<Point>>,
    /// Closed manifold mesh in project coordinates.
    pub triangles: Vec<[DVec3; 3]>,
    /// Architectural edges only, never triangulation diagonals.
    pub edges: Vec<[DVec3; 2]>,
    /// True if a slope-direction arrow was authored for a rising ramp.
    pub has_slope_arrow: bool,
    /// Longitudinal slab-side profile `[along, z]`, relative to base=0.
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
    let run = spec.run_m();
    let ux = (spec.end.x - spec.start.x) / run;
    let uy = (spec.end.y - spec.start.y) / run;
    let nx = -uy;
    let ny = ux;
    let at = |along: f64, across: f64, z: f64| {
        DVec3::new(
            f64::from(spec.start.x) + ux * along + nx * across,
            f64::from(spec.start.y) + uy * along + ny * across,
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
                f64::from(spec.start.x) + ux * along + nx * -half,
                f64::from(spec.start.y) + uy * along + ny * -half,
            ),
            Point::new(
                f64::from(spec.start.x) + ux * along + nx * half,
                f64::from(spec.start.y) + uy * along + ny * half,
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
        let center = |along: f64| {
            Point::new(
                f64::from(spec.start.x) + ux * along,
                f64::from(spec.start.y) + uy * along,
            )
        };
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
        plan_paths,
        triangles,
        edges,
        has_slope_arrow,
        section,
    })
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
}

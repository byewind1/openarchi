//! Exact analytic orthographic hidden-line removal (HLR) for derived
//! viewpoints. Occluders are projected triangles carrying depth `w` as an
//! affine map over the 2D projection plane; edge visibility is resolved with
//! exact half-space interval arithmetic, never rasterization.
use rstar::{
    AABB, RTree,
    primitives::{GeomWithData, Rectangle},
};
use std::collections::BTreeMap;

use glam::DVec3 as V;

/// Bump whenever occlusion semantics change so cached source hashes derived
/// before the change never masquerade as current output.
pub const HLR_VERSION: u32 = 2;
/// Hard budget of clipped occluder triangles for one derivation. Above it the
/// derivation honestly skips HLR instead of silently degrading.
pub const MAX_HLR_TRIANGLES: usize = 120_000;
/// Depth tolerance in metres: surfaces closer than this to the tested edge
/// never occlude it, which keeps coincident faces from self-erasing.
pub const DEPTH_EPS: f64 = 1e-4;
/// Visible sub-segments shorter than this (projected metres) are dropped.
/// Drawing-precision threshold: it also discards the sub-millimetre slivers
/// an edge leaves where it grazes an occluder boundary and recedes behind it.
pub const MIN_VISIBLE_SEGMENT_M: f64 = 1e-3;

/// Silhouette lookup quantizes triangle corners to this resolution, so
/// clipped or independently tessellated surfaces still share their edges.
pub const SILHOUETTE_QUANTUM_M: f64 = 1e-5;

fn quantized_vertex_key(p: V) -> [i64; 3] {
    [
        (p.x / SILHOUETTE_QUANTUM_M).round() as i64,
        (p.y / SILHOUETTE_QUANTUM_M).round() as i64,
        (p.z / SILHOUETTE_QUANTUM_M).round() as i64,
    ]
}

/// Deterministic view-direction silhouette edges for smooth curved surfaces.
///
/// An undirected edge is emitted once when it is shared by a strictly
/// front-facing triangle (`n . look < -1e-9`) and a non-front-facing triangle
/// (`n . look >= -1e-9`). Vertices are quantized to 1e-5 m only for the shared
/// edge lookup; returned points stay in their source coordinates. Hard box
/// edges already supplied by the mesh are filtered by the caller before the
/// candidate budget is spent, and all returned candidates still pass through
/// the existing exact `OccluderIndex` hidden-line removal and edge dedup.
pub fn silhouette_edges(triangles: impl IntoIterator<Item = [V; 3]>, look: V) -> Vec<[V; 2]> {
    let mut edges: BTreeMap<([i64; 3], [i64; 3]), (V, V, bool, bool)> = BTreeMap::new();
    for [a, b, c] in triangles {
        let n = (b - a).cross(c - a);
        if !n.is_finite() || n.length_squared() < 1e-18 {
            continue;
        }
        let is_front = n.dot(look) < -1e-9;
        for (p0, p1) in [(a, b), (b, c), (c, a)] {
            let k0 = quantized_vertex_key(p0);
            let k1 = quantized_vertex_key(p1);
            if k0 == k1 {
                continue;
            }
            let (key, va, vb) = if k0 <= k1 {
                ((k0, k1), p0, p1)
            } else {
                ((k1, k0), p1, p0)
            };
            let entry = edges.entry(key).or_insert((va, vb, false, false));
            if is_front {
                entry.2 = true;
            } else {
                entry.3 = true;
            }
        }
    }
    edges
        .into_values()
        .filter_map(|(a, b, front, non_front)| (front && non_front).then_some([a, b]))
        .collect()
}

/// One projected triangle occluder: a 2D projection plus depth `w` as an
/// affine function `w = wa*u + wb*v + wc` over the projection plane.
#[derive(Clone, Copy, Debug)]
pub struct Occluder2D {
    pub p: [[f64; 2]; 3],
    pub wa: f64,
    pub wb: f64,
    pub wc: f64,
    pub min_w: f64,
}

impl Occluder2D {
    /// Project one 3D triangle given its 2D `(u, v)` points and view depths.
    /// Returns `None` for degenerate projections (view-parallel planes).
    pub fn from_triangle(p: [[f64; 2]; 3], w: [f64; 3]) -> Option<Self> {
        let d1u = p[1][0] - p[0][0];
        let d1v = p[1][1] - p[0][1];
        let d2u = p[2][0] - p[0][0];
        let d2v = p[2][1] - p[0][1];
        let det = d1u * d2v - d1v * d2u;
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let d1w = w[1] - w[0];
        let d2w = w[2] - w[0];
        let wa = (d1w * d2v - d1v * d2w) / det;
        let wb = (d1u * d2w - d1w * d2u) / det;
        let wc = w[0] - wa * p[0][0] - wb * p[0][1];
        let min_w = w[0].min(w[1]).min(w[2]);
        if ![wa, wb, wc, min_w].iter().all(|v| v.is_finite()) {
            return None;
        }
        Some(Self {
            p,
            wa,
            wb,
            wc,
            min_w,
        })
    }

    fn depth_at(&self, u: f64, v: f64) -> f64 {
        self.wa * u + self.wb * v + self.wc
    }
}

/// Spatial index over occluder 2D envelopes for exact interval lookups.
pub struct OccluderIndex {
    tree: RTree<GeomWithData<Rectangle<[f64; 2]>, usize>>,
    occluders: Vec<Occluder2D>,
}

impl OccluderIndex {
    pub fn build(occluders: Vec<Occluder2D>) -> Self {
        let rectangles = occluders
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let min = [
                    o.p[0][0].min(o.p[1][0]).min(o.p[2][0]),
                    o.p[0][1].min(o.p[1][1]).min(o.p[2][1]),
                ];
                let max = [
                    o.p[0][0].max(o.p[1][0]).max(o.p[2][0]),
                    o.p[0][1].max(o.p[1][1]).max(o.p[2][1]),
                ];
                GeomWithData::new(Rectangle::from_corners(min, max), i)
            })
            .collect();
        Self {
            tree: RTree::bulk_load(rectangles),
            occluders,
        }
    }

    pub fn len(&self) -> usize {
        self.occluders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.occluders.is_empty()
    }

    /// Resolve the visible parameter sub-intervals `t in [0, 1]` of one
    /// segment `a -> b` (2D projection with per-endpoint view depths `wa`/`wb`)
    /// against every occluder strictly in front of it. Exact interval
    /// arithmetic: candidates come from an envelope query, then each triangle
    /// clips `[0, 1]` by its 2D half-spaces and compares affine depths.
    pub fn visible_intervals(&self, a: [f64; 2], wa: f64, b: [f64; 2], wb: f64) -> Vec<(f64, f64)> {
        let du = b[0] - a[0];
        let dv = b[1] - a[1];
        let projected_len = du.hypot(dv);
        if projected_len < 1e-12 {
            return Vec::new();
        }
        let w_edge = |t: f64| wa + (wb - wa) * t;
        let mut occluded: Vec<(f64, f64)> = Vec::new();
        let envelope = AABB::from_corners(
            [a[0].min(b[0]), a[1].min(b[1])],
            [a[0].max(b[0]), a[1].max(b[1])],
        );
        for candidate in self.tree.locate_in_envelope_intersecting(&envelope) {
            let o = &self.occluders[candidate.data];
            // A triangle entirely at or behind the segment's nearer end
            // cannot hide any part of it.
            if o.min_w >= wa.max(wb) - DEPTH_EPS {
                continue;
            }
            let mut t0: f64 = 0.;
            let mut t1: f64 = 1.;
            let mut outside = false;
            for k in 0..3 {
                let q0 = o.p[k];
                let q1 = o.p[(k + 1) % 3];
                let inside_ref = o.p[(k + 2) % 3];
                let ex = q1[0] - q0[0];
                let ey = q1[1] - q0[1];
                let side = |p: [f64; 2]| ex * (p[1] - q0[1]) - ey * (p[0] - q0[0]);
                let s_in = side(inside_ref);
                let sa = side(a);
                let sb = side(b);
                let (s0, s1) = if s_in < 0. { (-sa, -sb) } else { (sa, sb) };
                if s0 < -1e-12 && s1 < -1e-12 {
                    outside = true;
                    break;
                }
                if s0 < -1e-12 || s1 < -1e-12 {
                    let t_cross = s0 / (s0 - s1);
                    if s0 < -1e-12 {
                        t0 = t0.max(t_cross);
                    } else {
                        t1 = t1.min(t_cross);
                    }
                }
            }
            if outside || t1 <= t0 {
                continue;
            }
            let depth_diff = |t: f64| {
                let u = a[0] + du * t;
                let v = a[1] + dv * t;
                o.depth_at(u, v) - w_edge(t)
            };
            let d0 = depth_diff(t0);
            let d1 = depth_diff(t1);
            let hidden = |d: f64| d < -DEPTH_EPS;
            if hidden(d0) && hidden(d1) {
                occluded.push((t0, t1));
            } else if hidden(d0) != hidden(d1) {
                // The affine depth difference crosses the -DEPTH_EPS plane
                // exactly once inside [t0, t1].
                let t_cross = t0 + (-DEPTH_EPS - d0) * (t1 - t0) / (d1 - d0);
                if hidden(d0) {
                    occluded.push((t0, t_cross.min(t1)));
                } else {
                    occluded.push((t_cross.max(t0), t1));
                }
            }
        }
        // Merge occluded intervals and subtract them from [0, 1].
        occluded.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.total_cmp(&y.1)));
        let mut visible = Vec::new();
        let mut cursor = 0.;
        for (s, e) in occluded {
            if e <= cursor {
                continue;
            }
            if s > cursor {
                visible.push((cursor, s));
            }
            cursor = e;
            if cursor >= 1. {
                break;
            }
        }
        if cursor < 1. {
            visible.push((cursor, 1.));
        }
        visible.retain(|&(s, e)| (e - s) * projected_len > MIN_VISIBLE_SEGMENT_M);
        visible
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fully_occluded_segment_is_removed_and_partial_clip_is_exact() {
        // One occluder triangle covering u in [0, 1], v in [0, 1] at depth 0.
        let tri = Occluder2D::from_triangle([[0., 0.], [1., 0.], [0., 1.]], [0., 0., 0.]).unwrap();
        let index = OccluderIndex::build(vec![tri]);
        // A segment fully behind the triangle disappears.
        assert!(
            index
                .visible_intervals([0.1, 0.1], 1., [0.6, 0.4], 1.)
                .is_empty()
        );
        // A segment crossing the hypotenuse u + v = 1 is split exactly where
        // the segment meets the triangle's boundary half-space.
        let visible = index.visible_intervals([0.2, 0.2], 1., [1.8, 1.8], 1.);
        assert_eq!(visible.len(), 1);
        // The segment a + t*(b - a) exits the triangle at u + v = 1:
        // (0.2 + 1.6t) + (0.2 + 1.6t) = 1 -> t = 0.1875.
        assert!((visible[0].0 - 0.1875_f64).abs() < 1e-9);
        assert!((visible[0].1 - 1.).abs() < 1e-12);
        // A segment in front of the triangle survives untouched.
        let front = index.visible_intervals([0.2, 0.2], -0.5, [0.8, 0.8], -0.5);
        assert_eq!(front, vec![(0., 1.)]);
    }

    #[test]
    fn coincident_depths_never_self_occlude() {
        let tri = Occluder2D::from_triangle([[0., 0.], [1., 0.], [0., 1.]], [0., 0., 0.]).unwrap();
        let index = OccluderIndex::build(vec![tri]);
        // An edge lying exactly on the occluder plane keeps its full span.
        assert_eq!(
            index.visible_intervals([0.1, 0.1], 0., [0.6, 0.1], 0.),
            vec![(0., 1.)]
        );
        // Nearly coincident geometry within DEPTH_EPS stays visible too.
        assert_eq!(
            index.visible_intervals([0.1, 0.1], 0. - DEPTH_EPS / 2., [0.6, 0.1], 0.),
            vec![(0., 1.)]
        );
    }

    #[test]
    fn degenerate_projections_are_rejected_as_occluders() {
        // A triangle parallel to the view direction projects to a line.
        assert!(Occluder2D::from_triangle([[0., 0.], [1., 0.], [2., 0.]], [0., 1., 2.],).is_none());
        assert!(Occluder2D::from_triangle([[0., 0.]; 3], [0., 0., 0.]).is_none());
    }
}

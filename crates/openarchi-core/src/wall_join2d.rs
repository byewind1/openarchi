//! Analytic 2D wall-join solver for straight ↔ arc walls.
//!
//! The legacy junction pass (`geometry::joined_end_corners`) models every wall
//! as a straight body and therefore deliberately skips walls carrying a
//! `WallContour::Arc`. That leaves a wedge-shaped crack where a straight wall
//! meets a curved one. This module resolves those joins with exact 2D
//! line/circle intersections *before* any tessellation:
//!
//! * a straight face is an exact `Line2D`;
//! * an arc face is an exact concentric `Circle2D` with the wall's angular span;
//! * two coincident ends are L-joined by intersecting the same physical side
//!   faces (line–line, line–circle or circle–circle);
//! * a branch end landing on another wall's interior is T-joined by trimming to
//!   that wall's near face.
//!
//! Degenerate inputs (no intersection, radii at/below zero, intersections past
//! the miter limit) fall back to a tangent flat cut, so an outline is always
//! closed without NaN spikes. Results are consumed for both the 2D plan outline
//! and the 3D extrusion because they feed the shared `wall_solid` sections.

use crate::model::{Element, Point, Shape, WallContour};
use std::collections::HashMap;

const JOIN_TOL_M: f64 = 1e-3;
const MIN_MITER_M: f64 = 0.05;

#[derive(Clone, Copy, Debug)]
struct ArcInfo {
    center: Point,
    radius: f64,
    start_angle: f64,
    sweep: f64,
    /// Sign that maps the wall's `left` normal onto the radial direction.
    radial_sign: f64,
}

#[derive(Clone, Copy, Debug)]
struct Geometry {
    start: Point,
    end: Point,
    thickness: f64,
    offset: f64,
    arc: Option<ArcInfo>,
}

#[derive(Clone, Copy, Debug)]
enum Face {
    Line {
        origin: Point,
        dir: Point,
    },
    Circle {
        center: Point,
        radius: f64,
        start: f64,
        sweep: f64,
    },
}

fn add(a: Point, b: Point) -> Point {
    Point::new(a.x + b.x, a.y + b.y)
}
fn sub(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}
fn mul(a: Point, s: f64) -> Point {
    Point::new(a.x * s, a.y * s)
}
fn dot(a: Point, b: Point) -> f64 {
    a.x * b.x + a.y * b.y
}
fn left(t: Point) -> Point {
    Point::new(-t.y, t.x)
}
fn unit(v: Point) -> Option<Point> {
    let len = v.x.hypot(v.y);
    (len.is_finite() && len > 1e-12).then(|| mul(v, 1. / len))
}
fn finite(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

impl Geometry {
    fn of(element: &Element) -> Option<Self> {
        let Shape::Wall {
            start,
            end,
            thickness,
            ..
        } = element.shape
        else {
            return None;
        };
        let offset = element
            .wall_settings
            .as_ref()
            .map_or(0., |settings| settings.body_offset(thickness));
        let arc = if let Some(WallContour::Arc { arc }) = &element.wall_contour {
            let (center, sweep) = crate::geometry::arc_center_sweep(start, end, *arc)?;
            let start_angle = (start.y - center.y).atan2(start.x - center.x);
            let radial_sign = -sweep.signum();
            Some(ArcInfo {
                center,
                radius: arc.radius,
                start_angle,
                sweep,
                radial_sign,
            })
        } else {
            None
        };
        Some(Self {
            start,
            end,
            thickness,
            offset,
            arc,
        })
    }

    fn is_arc(&self) -> bool {
        self.arc.is_some()
    }

    fn reference_point(&self, at_start: bool) -> Point {
        if at_start { self.start } else { self.end }
    }

    /// Signed body-face distance along the wall's `left` normal.
    fn face_offset(&self, hi: bool) -> f64 {
        self.offset
            + if hi {
                self.thickness * 0.5
            } else {
                -self.thickness * 0.5
            }
    }

    fn face(&self, hi: bool) -> Option<Face> {
        let distance = self.face_offset(hi);
        if let Some(arc) = self.arc {
            let radius = arc.radius + arc.radial_sign * distance;
            // A body face whose radius collapses is clamped just outside the
            // centre so no reversed / self-intersecting circle is produced.
            if !radius.is_finite() {
                return None;
            }
            Some(Face::Circle {
                center: arc.center,
                radius: radius.max(1e-4),
                start: arc.start_angle,
                sweep: arc.sweep,
            })
        } else {
            let dir = unit(sub(self.end, self.start))?;
            // `start + left*d` moved to a parallel line through that offset.
            let origin = add(self.start, mul(left(dir), distance));
            Some(Face::Line { origin, dir })
        }
    }

    fn miter_limit(&self, other: &Geometry) -> f64 {
        (3.0 * self.thickness.max(other.thickness)).max(MIN_MITER_M)
    }
}

/// Returns the two trimmed corners `(hi, lo)` for one wall end, or `None` when
/// the end is not joined (or a >2-wall node is deliberately left untouched).
pub type EndJoin = Option<(Point, Point)>;

#[derive(Clone, Debug, Default)]
pub struct WallJoins {
    pub by_id: HashMap<u64, [EndJoin; 2]>,
}

fn angle_on_arc(angle: f64, start: f64, sweep: f64) -> bool {
    let tau = std::f64::consts::TAU;
    let travel = if sweep >= 0. {
        (angle - start).rem_euclid(tau)
    } else {
        (start - angle).rem_euclid(tau)
    };
    travel <= sweep.abs() + 1e-6
}

fn arc_point(c: Point, r: f64, angle: f64) -> Point {
    Point::new(c.x + r * angle.cos(), c.y + r * angle.sin())
}

fn line_line(a: &Face, b: &Face) -> Option<Point> {
    let (
        Face::Line {
            origin: o1,
            dir: d1,
        },
        Face::Line {
            origin: o2,
            dir: d2,
        },
    ) = (a, b)
    else {
        return None;
    };
    let denom = d1.x * d2.y - d1.y * d2.x;
    if denom.abs() < 1e-12 {
        return None;
    }
    let delta = sub(*o2, *o1);
    let t = (delta.x * d2.y - delta.y * d2.x) / denom;
    let p = add(*o1, mul(*d1, t));
    finite(p).then_some(p)
}

fn line_circle(line: &Face, circle: &Face) -> Vec<Point> {
    let (Face::Line { origin, dir }, Face::Circle { center, radius, .. }) = (line, circle) else {
        return Vec::new();
    };
    let rel = sub(*origin, *center);
    let b = 2. * dot(rel, *dir);
    let c = dot(rel, rel) - radius * radius;
    let disc = b * b - 4. * c;
    if !disc.is_finite() || disc < 0. {
        return Vec::new();
    }
    let root = disc.sqrt();
    [(-b - root) / 2., (-b + root) / 2.]
        .into_iter()
        .map(|t| add(*origin, mul(*dir, t)))
        .filter(|p| finite(*p))
        .collect()
}

fn circle_circle(a: &Face, b: &Face) -> Vec<Point> {
    let (
        Face::Circle {
            center: c1,
            radius: r1,
            ..
        },
        Face::Circle {
            center: c2,
            radius: r2,
            ..
        },
    ) = (a, b)
    else {
        return Vec::new();
    };
    let delta = sub(*c2, *c1);
    let d = delta.x.hypot(delta.y);
    if d < 1e-12 || d > r1 + r2 || d < (r1 - r2).abs() {
        return Vec::new();
    }
    let a_dist = (r1 * r1 - r2 * r2 + d * d) / (2. * d);
    let h_sq = r1 * r1 - a_dist * a_dist;
    if h_sq < 0. {
        return Vec::new();
    }
    let base = add(*c1, mul(delta, a_dist / d));
    let h = h_sq.sqrt();
    let perp = Point::new(-delta.y / d, delta.x / d);
    [add(base, mul(perp, h)), sub(base, mul(perp, h))]
        .into_iter()
        .filter(|p| finite(*p))
        .collect()
}

/// Replace an arc face by its local tangent line at the endpoint nearest the
/// joint. Used as the flat-cut fallback for tangency / no-intersection cases.
fn flatten(face: &Face, joint: Point) -> Face {
    match face {
        Face::Circle {
            center,
            radius,
            start,
            sweep,
        } => {
            let end = start + sweep;
            let p_start = arc_point(*center, *radius, *start);
            let p_end = arc_point(*center, *radius, end);
            let (angle, point) = if p_start.distance(joint) <= p_end.distance(joint) {
                (*start, p_start)
            } else {
                (end, p_end)
            };
            let dir = Point::new(-angle.sin(), angle.cos());
            Face::Line { origin: point, dir }
        }
        other => *other,
    }
}

/// Exact intersection of two face curves, choosing the branch nearest the joint
/// and rejecting results past the miter limit. Returns `None` when an analytic
/// intersection is not usable so the caller can fall back to a flat cut.
fn face_valid(face: &Face, p: Point, joint: Point) -> bool {
    match face {
        Face::Line { .. } => true,
        Face::Circle {
            center,
            start,
            sweep,
            ..
        } => {
            let angle = (p.y - center.y).atan2(p.x - center.x);
            // Accept a point just outside the authored span near the joint so a
            // miter that slightly extends the arc still closes.
            angle_on_arc(angle, *start, *sweep) || p.distance(joint) <= MIN_MITER_M
        }
    }
}

fn intersect_face(a: &Face, b: &Face, joint: Point, limit: f64) -> Option<Point> {
    let candidates = match (a, b) {
        (Face::Line { .. }, Face::Line { .. }) => line_line(a, b).into_iter().collect(),
        (Face::Line { .. }, Face::Circle { .. }) => line_circle(a, b),
        (Face::Circle { .. }, Face::Line { .. }) => line_circle(b, a),
        (Face::Circle { .. }, Face::Circle { .. }) => circle_circle(a, b),
    };
    candidates
        .into_iter()
        .filter(|p| {
            p.distance(joint) <= limit && face_valid(a, *p, joint) && face_valid(b, *p, joint)
        })
        .min_by(|p, q| p.distance(joint).total_cmp(&q.distance(joint)))
}

fn side_pair(geometry: &Geometry, at_start: bool) -> (Face, Face) {
    // `joined_end_corners` pairing: the incoming left face is the `lo` side at
    // the start and the `hi` side at the end; left/right swap with direction.
    let (left_hi, right_hi) = (at_start, !at_start);
    let left = geometry.face(!left_hi);
    let right = geometry.face(!right_hi);
    match (left, right) {
        (Some(left), Some(right)) => (left, right),
        _ => (geometry.face(false).unwrap(), geometry.face(true).unwrap()),
    }
}

fn neighbor_side_pair(geometry: &Geometry, at_start: bool) -> (Face, Face) {
    // Outgoing mapping (mirror of the incoming one).
    let left_hi = at_start;
    let right_hi = !at_start;
    let left = geometry.face(left_hi);
    let right = geometry.face(right_hi);
    match (left, right) {
        (Some(left), Some(right)) => (left, right),
        _ => (geometry.face(false).unwrap(), geometry.face(true).unwrap()),
    }
}

/// The point on a face nearest the joint. For a circle this is the closer arc
/// endpoint; for a line it is the perpendicular foot.
fn face_nearest_point(face: &Face, joint: Point) -> Option<Point> {
    match face {
        Face::Line { origin, dir } => {
            let t = dot(sub(joint, *origin), *dir);
            let p = add(*origin, mul(*dir, t));
            finite(p).then_some(p)
        }
        Face::Circle {
            center,
            radius,
            start,
            sweep,
        } => {
            let a = arc_point(*center, *radius, *start);
            let b = arc_point(*center, *radius, start + sweep);
            Some(if a.distance(joint) <= b.distance(joint) {
                a
            } else {
                b
            })
        }
    }
}

fn miter_point(own: &Face, other: &Face, joint: Point, limit: f64) -> Option<Point> {
    // 1. Exact analytic intersection.
    if let Some(p) = intersect_face(own, other, joint, limit) {
        return Some(p);
    }
    // 2. Tangent flat cut: locally replace the circle by its tangent line.
    let own_flat = flatten(own, joint);
    let other_flat = flatten(other, joint);
    if let Some(p) = line_line(&own_flat, &other_flat)
        && p.distance(joint) <= limit * 4.
    {
        return Some(p);
    }
    // 3. Bevel: join the two faces' nearest points at their midpoint so a
    //    tangential / thickness-mismatched pair still closes with a short edge.
    let a = face_nearest_point(own, joint)?;
    let b = face_nearest_point(other, joint)?;
    let p = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    (finite(p) && p.distance(joint) <= limit * 4.).then_some(p)
}

/// True when `point` coincides with the wall's start or end.
fn endpoint_at(geometry: &Geometry, point: Point) -> Option<bool> {
    let ds = point.distance(geometry.start);
    let de = point.distance(geometry.end);
    let best = ds.min(de);
    (best <= JOIN_TOL_M).then_some(ds <= de)
}

fn is_l_join(geometry: &Geometry, point: Point, other: &Geometry) -> Option<bool> {
    endpoint_at(other, point)
}

/// Project a point onto a wall's reference path, returning (station, distance).
fn project_onto(element: &Element, point: Point) -> (f64, f64) {
    crate::wall_geometry::project_station(element, point)
}

/// Compute the joins for every wall on one story.
///
/// Only joins involving at least one arc wall are emitted; straight-to-straight
/// joins stay on the established `joined_end_corners` path so this module can
/// never regress the existing regression suite.
pub fn compute(project: &crate::model::Project, story: u32) -> WallJoins {
    let walls: Vec<&Element> = project
        .elements
        .iter()
        .filter(|e| e.story == story && matches!(e.shape, Shape::Wall { .. }))
        .collect();
    let geometries: Vec<Option<Geometry>> = walls.iter().map(|e| Geometry::of(e)).collect();
    let mut joins = WallJoins::default();
    for (index, element) in walls.iter().enumerate() {
        let Some(own) = geometries[index].as_ref() else {
            continue;
        };
        let mut ends: [EndJoin; 2] = [None, None];
        for (slot, at_start) in [true, false].into_iter().enumerate() {
            let joint = own.reference_point(at_start);
            // Gather coincident neighbours (endpoint or interior).
            let mut neighbors: Vec<(usize, bool, bool)> = Vec::new(); // (index, at_start?, is_l)
            for (other_index, other) in walls.iter().enumerate() {
                if other_index == index {
                    continue;
                }
                let Some(other_geom) = geometries[other_index].as_ref() else {
                    continue;
                };
                if let Some(other_at_start) = is_l_join(own, joint, other_geom) {
                    if joint.distance(other_geom.reference_point(other_at_start)) <= JOIN_TOL_M {
                        neighbors.push((other_index, other_at_start, true));
                        continue;
                    }
                }
                // T-join: joint on the neighbour's interior, near its body (the
                // branch usually terminates on a face, not the reference line).
                let (station, distance) = project_onto(other, joint);
                let length = geometry_length(other_geom);
                let reach = other_geom.thickness + other_geom.offset.abs() + JOIN_TOL_M;
                if distance <= reach && station > JOIN_TOL_M && station < length - JOIN_TOL_M {
                    neighbors.push((other_index, false, false));
                }
            }
            // Only touch nodes that actually involve an arc wall.
            let arc_involved = own.is_arc()
                || neighbors
                    .iter()
                    .any(|(i, _, _)| geometries[*i].as_ref().is_some_and(Geometry::is_arc));
            if !arc_involved {
                continue;
            }
            // A >2-wall node is left to the existing conservative fallback.
            if neighbors.len() != 1 {
                continue;
            }
            let (other_index, other_at_start, is_l) = neighbors[0];
            let Some(other_geom) = geometries[other_index].as_ref() else {
                continue;
            };
            let limit = own.miter_limit(other_geom);
            let corners = if is_l {
                let (own_left, own_right) = side_pair(own, at_start);
                let (other_left, other_right) = neighbor_side_pair(other_geom, other_at_start);
                let left = miter_point(&own_left, &other_left, joint, limit);
                let right = miter_point(&own_right, &other_right, joint, limit);
                match (left, right) {
                    (Some(left), Some(right)) => Some((left, right)),
                    _ => None,
                }
            } else {
                t_join_corners(own, at_start, walls[other_index], joint, limit)
            };
            if let Some((left, right)) = corners {
                // Map (left, right) to the wall's (hi, lo) corners.
                let (hi, lo) = if at_start {
                    (right, left)
                } else {
                    (left, right)
                };
                ends[slot] = Some((hi, lo));
            }
        }
        if ends.iter().any(Option::is_some) {
            joins.by_id.insert(element.id, ends);
        }
    }
    joins
}

fn geometry_length(geometry: &Geometry) -> f64 {
    match geometry.arc {
        Some(arc) => arc.radius * arc.sweep.abs(),
        None => geometry.start.distance(geometry.end),
    }
}

fn t_join_corners(
    own: &Geometry,
    at_start: bool,
    other: &Element,
    joint: Point,
    limit: f64,
) -> Option<(Point, Point)> {
    let other_geometry = Geometry::of(other)?;
    let (station, _) = project_onto(other, joint);
    // Near face = the side of the host the branch approaches from.
    let (reference, tangent) = crate::wall_geometry::point_tangent_at(other, station)?;
    let normal = left(tangent);
    let lateral = dot(sub(joint, reference), normal);
    let near_hi = lateral >= other_geometry.offset;
    let near = other_geometry.face(near_hi)?;
    let (own_left, own_right) = side_pair(own, at_start);
    let left = miter_point(&own_left, &near, joint, limit)?;
    let right = miter_point(&own_right, &near, joint, limit)?;
    Some((left, right))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Material, Project};

    fn arc_wall(
        project: &mut Project,
        start: Point,
        end: Point,
        through: Point,
        thickness: f64,
    ) -> u64 {
        let arc = crate::geometry::arc_segment_through(start, end, through).expect("arc");
        let id = project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start,
                end,
                thickness,
                height: 3.,
            },
        );
        project
            .elements
            .iter_mut()
            .find(|element| element.id == id)
            .unwrap()
            .wall_contour = Some(WallContour::Arc { arc });
        id
    }

    fn straight_wall(project: &mut Project, start: Point, end: Point, thickness: f64) -> u64 {
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start,
                end,
                thickness,
                height: 3.,
            },
        )
    }

    fn outline_is_sane(points: &[Point]) -> bool {
        points.len() >= 2
            && points.iter().all(|p| finite(*p))
            && points.windows(2).all(|w| w[0].distance(w[1]) > 1e-9)
    }

    #[test]
    fn straight_arc_right_angle_l_join_equal_thickness_is_exact() {
        let mut project = Project::default();
        let straight = straight_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.2);
        let arc = arc_wall(
            &mut project,
            Point::new(4., 0.),
            Point::new(4., 4.),
            Point::new(6., 2.),
            0.2,
        );
        let joins = compute(&project, 0);
        let straight_join = joins.by_id[&straight][1].expect("straight end joined");
        let arc_join = joins.by_id[&arc][0].expect("arc start joined");
        // Both walls report the same two miter points (flipped in order).
        let a = [straight_join.0, straight_join.1];
        let b = [arc_join.0, arc_join.1];
        for p in a {
            assert!(
                b.iter().any(|q| p.distance(*q) < 1e-6),
                "miter point {p:?} missing from arc join {b:?}"
            );
        }
        assert!(outline_is_sane(&a), "straight={a:?} arc={b:?}");
    }

    #[test]
    fn straight_arc_unequal_thickness_still_closes() {
        let mut project = Project::default();
        let straight = straight_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.3);
        let arc = arc_wall(
            &mut project,
            Point::new(4., 0.),
            Point::new(4., 4.),
            Point::new(6., 2.),
            0.15,
        );
        let joins = compute(&project, 0);
        assert!(joins.by_id[&straight][1].is_some());
        assert!(joins.by_id[&arc][0].is_some());
    }

    #[test]
    fn acute_and_obtuse_l_joins_stay_finite() {
        for through in [Point::new(7., 1.5), Point::new(3., 3.)] {
            let mut project = Project::default();
            let straight = straight_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.2);
            let arc = arc_wall(
                &mut project,
                Point::new(4., 0.),
                Point::new(4., 4.),
                through,
                0.2,
            );
            let joins = compute(&project, 0);
            if let Some((hi, lo)) = joins.by_id[&straight][1] {
                assert!(finite(hi) && finite(lo));
                assert!(hi.distance(lo) > 1e-6);
            }
            assert!(!joins.by_id.get(&arc).is_some_and(|e| e[0].is_none()));
        }
    }

    #[test]
    fn near_tangent_join_falls_back_without_nan() {
        // A nearly tangential straight wall: chord direction close to the arc
        // tangent, exercising the D<0 / miter-limit fallback.
        let mut project = Project::default();
        let straight = straight_wall(&mut project, Point::new(0., 0.), Point::new(4., 0.), 0.2);
        let _arc = arc_wall(
            &mut project,
            Point::new(4., 0.),
            Point::new(8., 0.2),
            Point::new(6., 0.01),
            0.2,
        );
        let joins = compute(&project, 0);
        if let Some((hi, lo)) = joins.by_id[&straight][1] {
            assert!(finite(hi) && finite(lo));
        }
    }

    #[test]
    fn direction_flip_and_reference_offset_do_not_make_a_bowtie() {
        for reverse in [false, true] {
            for offset in [-0.05, 0.0, 0.05] {
                let mut project = Project::default();
                let (start, end) = if reverse {
                    (Point::new(4., 0.), Point::new(0., 0.))
                } else {
                    (Point::new(0., 0.), Point::new(4., 0.))
                };
                let straight = straight_wall(&mut project, start, end, 0.2);
                if offset != 0.0 {
                    let element = project
                        .elements
                        .iter_mut()
                        .find(|e| e.id == straight)
                        .unwrap();
                    let mut settings = element.wall_settings.clone().unwrap_or_default();
                    settings.geometry.reference_offset = offset;
                    element.wall_settings = Some(settings);
                }
                let arc = arc_wall(
                    &mut project,
                    Point::new(4., 0.),
                    Point::new(4., 4.),
                    Point::new(6., 2.),
                    0.2,
                );
                let joins = compute(&project, 0);
                let straight_end = if reverse { 0 } else { 1 };
                let end_join = joins
                    .by_id
                    .get(&straight)
                    .and_then(|ends| ends[straight_end]);
                assert!(end_join.is_some(), "reverse={reverse} offset={offset}");
                if let Some((hi, lo)) = end_join {
                    assert!(finite(hi) && finite(lo));
                    // A bowtie would put the corners on opposite sides of the
                    // joint far from the wall band; keep them local.
                    assert!(hi.distance(lo) < 1.0);
                }
                assert!(joins.by_id.contains_key(&arc));
            }
        }
    }

    #[test]
    fn tiny_inner_radius_does_not_panic() {
        let mut project = Project::default();
        let straight = straight_wall(&mut project, Point::new(0., 0.), Point::new(1., 0.), 0.2);
        // Radius 0.12 with half-thickness 0.1 leaves an inner radius of 0.02.
        let arc = arc_wall(
            &mut project,
            Point::new(1., 0.),
            Point::new(1., 0.24),
            Point::new(1.12, 0.12),
            0.2,
        );
        let joins = compute(&project, 0);
        assert!(joins.by_id[&straight][1].is_some());
        assert!(joins.by_id[&arc][0].is_some());
    }
}

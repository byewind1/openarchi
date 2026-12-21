//! Authored upper/lower control displacements and checked edge edits. Display
//! samples and triangles are derived, never stored as a second project model.
use super::*;
use crate::derived_geometry::{VolumeSource, inspect_closed_surface};
use glam::DVec3 as V;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VertexOffsets {
    pub lower: [f64; 3],
    pub upper: [f64; 3],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    Upper,
    Lower,
    Vertical,
    Surface,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MassEdge {
    pub index: usize,
    pub kind: EdgeKind,
}
pub fn node_count(spec: &ConceptMassSpec) -> usize {
    if let Some(p) = &spec.polyhedron {
        return p.vertices.len();
    }
    spec.outline.len() + spec.holes.iter().map(Vec::len).sum::<usize>()
}
pub fn edge_from_id(spec: &ConceptMassSpec, id: usize) -> Option<MassEdge> {
    if let Some(p) = &spec.polyhedron {
        return (id < p.edges().ok()?.len()).then_some(MassEdge {
            index: id,
            kind: EdgeKind::Surface,
        });
    }
    let n = node_count(spec);
    if n == 0 || id >= n * 3 {
        return None;
    }
    Some(MassEdge {
        index: id % n,
        kind: match id / n {
            0 => EdgeKind::Upper,
            1 => EdgeKind::Lower,
            _ => EdgeKind::Vertical,
        },
    })
}
pub fn edge_id(spec: &ConceptMassSpec, edge: MassEdge) -> usize {
    if spec.polyhedron.is_some() {
        return edge.index;
    }
    edge.index
        + node_count(spec)
            * match edge.kind {
                EdgeKind::Upper => 0,
                EdgeKind::Lower => 1,
                EdgeKind::Vertical | EdgeKind::Surface => 2,
            }
}
fn key(p: V) -> [u64; 3] {
    p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() })
}
pub fn offsets(spec: &ConceptMassSpec, index: usize, upper: bool) -> V {
    spec.deformation.get(index).map_or(V::ZERO, |o| {
        V::from_array(if upper { o.upper } else { o.lower })
    })
}
pub fn control_points(spec: &ConceptMassSpec, base: f64) -> Vec<[V; 2]> {
    if let Some(p) = &spec.polyhedron {
        return p
            .vertices
            .iter()
            .map(|q| {
                let p = V::from_array(*q) + V::Z * base;
                [p, p]
            })
            .collect();
    }
    spec.outline
        .iter()
        .chain(spec.holes.iter().flatten())
        .enumerate()
        .map(|(i, p)| {
            let a = V::new(p.x, p.y, base + spec.bottom_offset);
            [
                a + offsets(spec, i, false),
                a + V::Z * spec.height + offsets(spec, i, true),
            ]
        })
        .collect()
}
pub fn edge_nodes(spec: &ConceptMassSpec, edge: MassEdge) -> Result<[(usize, bool); 2], String> {
    let mut start = 0;
    for ring in std::iter::once(&spec.outline).chain(&spec.holes) {
        if edge.index < start + ring.len() {
            let i = edge.index;
            let j = start + (i - start + 1) % ring.len();
            return Ok(match edge.kind {
                EdgeKind::Upper => [(i, true), (j, true)],
                EdgeKind::Lower => [(i, false), (j, false)],
                EdgeKind::Vertical => [(i, false), (i, true)],
                EdgeKind::Surface => return Err("Invalid concept mass edge".into()),
            });
        }
        start += ring.len();
    }
    Err("Invalid edit parameters".into())
}
pub fn moved_edge(source: &Element, edge: MassEdge, delta: V) -> Result<Element, String> {
    let Shape::ConceptMass { spec } = &source.shape else {
        return Err("Element is not a concept mass".into());
    };
    if !delta.is_finite() {
        return Err("Invalid edit parameters".into());
    }
    if spec.polyhedron.is_some() {
        return super::surface::move_edge(source, edge.index, delta);
    }
    let nodes = edge_nodes(spec, edge)?;
    if delta.length() < 1e-9 {
        spec.validate()?;
        return Ok(source.clone());
    }
    let mut next = spec.clone();
    if next.deformation.is_empty() {
        next.deformation
            .resize(node_count(spec), VertexOffsets::default());
    }
    for &(i, upper) in &nodes {
        let at = if upper {
            &mut next.deformation[i].upper
        } else {
            &mut next.deformation[i].lower
        };
        *at = (V::from_array(*at) + delta).to_array();
    }
    if next
        .deformation
        .iter()
        .all(|o| V::from_array(o.upper).length() < 1e-10 && V::from_array(o.lower).length() < 1e-10)
    {
        next.deformation.clear();
    }
    normalize(&mut next);
    if let Err(error) = next.validate() {
        let points: Vec<_> = nodes
            .iter()
            .map(|(i, upper)| control_points(spec, 0.)[*i][usize::from(*upper)])
            .collect();
        return super::surface::collapsed_legacy_points(source, &points, delta)?.ok_or(error);
    }
    let mut result = source.clone();
    result.shape = Shape::ConceptMass { spec: next };
    Ok(result)
}
pub fn source_edge_path(a: Point, b: Point, arc: Option<ArcSegment>) -> Vec<Point> {
    let Some((center, sweep)) = arc.and_then(|arc| crate::geometry::arc_center_sweep(a, b, arc))
    else {
        return vec![a, b];
    };
    let arc = arc.unwrap();
    let steps = ((sweep.abs()
        / crate::precision::GeometryContext::SAMPLING.polyline_arc_max_step_rad)
        .ceil() as usize)
        .max(1);
    let angle = (a.y - center.y).atan2(a.x - center.x);
    (0..=steps)
        .map(|i| {
            if i == 0 {
                a
            } else if i == steps {
                b
            } else {
                let theta = angle + sweep * (i as f64 / steps as f64);
                Point::new(
                    center.x + arc.radius * theta.cos(),
                    center.y + arc.radius * theta.sin(),
                )
            }
        })
        .collect()
}
/// A sampled point on each authored edge with its exact interpolation station.
fn samples(spec: &ConceptMassSpec) -> Vec<(Point, usize, usize, f64)> {
    let contour = spec.contour();
    let mut result = vec![];
    let mut start = 0;
    for ring in std::iter::once(&contour).chain(&contour.holes) {
        for (i, &a) in ring.points.iter().enumerate() {
            let j = (i + 1) % ring.points.len();
            let b = ring.points[j];
            let path = source_edge_path(a, b, ring.arcs.get(i).and_then(|a| *a));
            let count = path.len() - 1;
            for (k, p) in path.into_iter().take(count).enumerate() {
                result.push((p, start + i, start + j, k as f64 / count as f64));
            }
        }
        start += ring.points.len();
    }
    result
}
/// Build an exact lookup once for all shared mesh vertices: every neighbouring
/// face receives bit-identical moved endpoints, including arc display samples.
pub(super) fn apply(
    spec: &ConceptMassSpec,
    base: f64,
    g: &mut crate::slab_geometry::DerivedSlab,
) -> Result<(), String> {
    let samples = samples(spec);
    let reference_paths = g.plan_paths.clone();
    let reference_pairs = g.vertex_pairs.clone();
    let z0 = base + spec.bottom_offset;
    let z1 = z0 + spec.height;
    let mut lookup = BTreeMap::new();
    for p in g
        .triangles()
        .flatten()
        .chain(g.edges.iter().flatten().copied())
    {
        lookup.entry(key(p)).or_insert_with(|| {
            let q = Point::new(p.x, p.y);
            let (_, a, b, t) = samples
                .iter()
                .min_by(|a, b| a.0.distance(q).total_cmp(&b.0.distance(q)))
                .unwrap();
            let upper = (p.z - z1).abs() < (p.z - z0).abs();
            p + offsets(spec, *a, upper).lerp(offsets(spec, *b, upper), *t)
        });
    }
    let warp = |p: V| lookup[&key(p)];
    for (_, q) in &mut g.sides {
        *q = q.map(warp);
    }
    for e in &mut g.edges {
        *e = e.map(warp);
    }
    for e in &mut g.vertex_pairs {
        *e = e.map(warp);
    }
    // Re-triangulate actual projected boundaries after XY edits. Keeping the
    // old diagonal can flip a triangle even though the moved outline is valid.
    // Every output uses the very same canonical boundary vertices as the sides.
    g.caps.clear();
    for upper in [true, false] {
        let rings: Vec<Vec<V>> = reference_paths
            .iter()
            .map(|ring| {
                ring.iter()
                    .map(|q| {
                        let (index, pair) = reference_pairs
                            .iter()
                            .enumerate()
                            .min_by(|(_, a), (_, b)| {
                                Point::new(a[0].x, a[0].y)
                                    .distance(*q)
                                    .total_cmp(&Point::new(b[0].x, b[0].y).distance(*q))
                            })
                            .unwrap();
                        let layer = if (pair[0].z - z1).abs() < (pair[0].z - z0).abs() {
                            usize::from(!upper)
                        } else {
                            usize::from(upper)
                        };
                        g.vertex_pairs[index][layer]
                    })
                    .collect()
            })
            .collect();
        let mut contour = SlabContour {
            points: rings[0].iter().map(|p| Point::new(p.x, p.y)).collect(),
            ..Default::default()
        };
        contour.holes = rings
            .iter()
            .skip(1)
            .map(|ring| SlabContour {
                points: ring.iter().map(|p| Point::new(p.x, p.y)).collect(),
                ..Default::default()
            })
            .collect();
        crate::slab_geometry::validate_contour(&contour)
            .map_err(|_| "Concept mass edges would make adjacent faces intersect")?;
        let xy_key = |x: f64, y: f64| {
            [
                if x == 0. { 0 } else { x.to_bits() },
                if y == 0. { 0 } else { y.to_bits() },
            ]
        };
        let actual: BTreeMap<_, _> = rings
            .iter()
            .flatten()
            .map(|&p| (xy_key(p.x, p.y), p))
            .collect();
        for t in crate::derived_geometry::triangulate_with_boundary(
            &crate::slab_geometry::polygon_contour(&contour),
        ) {
            let mut t = t.map(|p| actual[&xy_key(p.x, p.y)]);
            if ((t[1] - t[0]).cross(t[2] - t[0]).z > 0.) != upper {
                t.swap(1, 2);
            }
            g.caps.push(t);
        }
    }
    finish_geometry(spec, base, g, true)
}
pub(super) fn finish_geometry(
    spec: &ConceptMassSpec,
    base: f64,
    g: &mut crate::slab_geometry::DerivedSlab,
    folds: bool,
) -> Result<(), String> {
    let triangles: Vec<_> = g.triangles().collect();
    let metrics =
        inspect_closed_surface(&triangles).map_err(|_| "Invalid concept mass deformation")?;
    if metrics.signed_volume_m3 <= 1e-8 || metrics.component_count != 1 {
        return Err("Invalid concept mass deformation".into());
    }
    reject_intersections(&triangles)?;
    if metrics
        .bounds
        .iter()
        .any(|p| p.x.abs() >= 100000. || p.y.abs() >= 100000.)
        || metrics.bounds[1].z - metrics.bounds[0].z > 100.
    {
        return Err("Invalid concept mass deformation".into());
    }
    g.authored_vertices = Some(if let Some(p) = &spec.polyhedron {
        p.vertices
            .iter()
            .map(|p| V::from_array(*p) + V::Z * base)
            .collect()
    } else {
        control_points(spec, base).into_iter().flatten().collect()
    });
    g.bounds = metrics.bounds;
    g.volume_m3 = metrics.signed_volume_m3;
    g.sampled_volume_m3 = g.volume_m3;
    g.volume_source = VolumeSource::SampledSurface;
    // Projection is the union of all actual surface triangles, so overhangs and
    // lower edges remain selectable in plan and area is never the old prism area.
    use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};
    let mut projection = MultiPolygon::new(vec![]);
    for t in &triangles {
        let a = Point::new(t[0].x, t[0].y);
        let b = Point::new(t[1].x, t[1].y);
        let c = Point::new(t[2].x, t[2].y);
        if ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs() < 1e-10 {
            continue;
        }
        let polygon = Polygon::new(
            LineString::new(vec![
                Coord { x: a.x, y: a.y },
                Coord { x: b.x, y: b.y },
                Coord { x: c.x, y: c.y },
                Coord { x: a.x, y: a.y },
            ]),
            vec![],
        );
        projection = projection.union(&polygon);
    }
    if projection.0.len() != 1 {
        return Err("Invalid concept mass deformation".into());
    }
    g.plan_area_m2 = projection.unsigned_area();
    g.plan_paths = projection
        .0
        .iter()
        .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
        .map(|ring| {
            // Boolean projection can emit adjacent stations a few nanometres
            // apart at an otherwise shared corner. They are below the kernel's
            // 1µm boundary tolerance, not real 3D edges. Normalize this derived
            // footprint only; the checked solid and its vertices stay exact.
            let mut points: Vec<Point> = Vec::new();
            for p in &ring.0[..ring.0.len() - 1] {
                let p = Point::new(p.x, p.y);
                if points.last().is_none_or(|q| q.distance(p) >= 1e-6) {
                    points.push(p);
                }
            }
            if points.len() > 1 && points[0].distance(*points.last().unwrap()) < 1e-6 {
                points.pop();
            }
            points
        })
        .collect();
    g.plan_triangles = projection
        .0
        .iter()
        .flat_map(crate::derived_geometry::triangulate_with_boundary)
        .map(|t| t.map(|p| Point::new(p.x, p.y)))
        .collect();
    // Add only visible folds, not every triangulation diagonal of a flat face.
    let mut seams: BTreeMap<([u64; 3], [u64; 3]), (V, [V; 2])> = BTreeMap::new();
    for t in triangles.iter().filter(|_| folds) {
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize();
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let k = if key(a) < key(b) {
                (key(a), key(b))
            } else {
                (key(b), key(a))
            };
            if let Some((old, e)) = seams.remove(&k) {
                if old.cross(n).length() > 1e-6 {
                    g.edges.push(e);
                }
            } else {
                seams.insert(k, (n, [a, b]));
            }
        }
    }
    Ok(())
}
fn allowed(p: V, shared: &[V]) -> bool {
    if shared.iter().any(|q| p.distance(*q) < 1e-7) {
        return true;
    }
    if shared.len() == 2 {
        let d = shared[1] - shared[0];
        let t = (p - shared[0]).dot(d) / d.length_squared();
        return (-1e-8..=1. + 1e-8).contains(&t) && p.distance(shared[0] + d * t) < 1e-7;
    }
    false
}
fn coplanar_overlap(a: [V; 3], b: [V; 3], normal: V) -> bool {
    let axis = if normal.x.abs() > normal.y.abs() && normal.x.abs() > normal.z.abs() {
        0
    } else if normal.y.abs() > normal.z.abs() {
        1
    } else {
        2
    };
    let project = |p: V| {
        let p = p - a[0];
        match axis {
            0 => [p.y, p.z],
            1 => [p.z, p.x],
            _ => [p.x, p.y],
        }
    };
    let cross = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    let a = a.map(project);
    let b = b.map(project);
    let sign = cross(b[0], b[1], b[2]).signum();
    let mut poly = a.to_vec();
    for i in 0..3 {
        let mut next = vec![];
        if poly.is_empty() {
            return false;
        }
        for j in 0..poly.len() {
            let p = poly[j];
            let q = poly[(j + 1) % poly.len()];
            let dp = sign * cross(b[i], b[(i + 1) % 3], p);
            let dq = sign * cross(b[i], b[(i + 1) % 3], q);
            if dp >= 0. {
                next.push(p);
            }
            if (dp >= 0.) != (dq >= 0.) {
                let t = dp / (dp - dq);
                next.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }
        poly = next;
    }
    let area = poly
        .iter()
        .zip(poly.iter().cycle().skip(1))
        .take(poly.len())
        .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
        .sum::<f64>()
        .abs();
    area > 1e-10
        * cross(a[0], a[1], a[2])
            .abs()
            .max(cross(b[0], b[1], b[2]).abs())
            .max(1e-6)
}
fn collide(a: [V; 3], b: [V; 3]) -> bool {
    let shared: Vec<_> = a
        .iter()
        .copied()
        .filter(|p| b.iter().any(|q| p.distance(*q) < 1e-8))
        .collect();
    let na = (a[1] - a[0]).cross(a[2] - a[0]).normalize();
    let nb = (b[1] - b[0]).cross(b[2] - b[0]).normalize();
    if na.cross(nb).length() < 1e-8 && b.iter().all(|p| (*p - a[0]).dot(na).abs() < 1e-8) {
        return coplanar_overlap(a, b, na);
    }
    for (one, other) in [(a, b), (b, a)] {
        for i in 0..3 {
            let origin = one[i];
            let d = one[(i + 1) % 3] - origin;
            if let Some(t) = crate::geometry::ray_triangle(origin, d, other[0], other[1], other[2])
                && (-1e-8..=1. + 1e-8).contains(&t)
                && !allowed(origin + d * t, &shared)
            {
                return true;
            }
        }
    }
    false
}
fn reject_intersections(triangles: &[[V; 3]]) -> Result<(), String> {
    let mut bounds: Vec<_> = triangles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            (
                t.iter().copied().fold(V::splat(f64::INFINITY), V::min),
                t.iter().copied().fold(V::splat(f64::NEG_INFINITY), V::max),
                i,
            )
        })
        .collect();
    bounds.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    for i in 0..bounds.len() {
        let (lo, hi, ai) = bounds[i];
        for &(l, h, bi) in &bounds[i + 1..] {
            if l.x > hi.x + 1e-8 {
                break;
            }
            if l.y > hi.y + 1e-8 || h.y < lo.y - 1e-8 || l.z > hi.z + 1e-8 || h.z < lo.z - 1e-8 {
                continue;
            }
            if collide(triangles[ai], triangles[bi]) {
                return Err("Concept mass edges would make adjacent faces intersect".into());
            }
        }
    }
    Ok(())
}

pub fn face_normal(source: &Element, face: super::MassFace, _at: V) -> Result<V, String> {
    let mesh = super::derive(source, 0.).map_err(|e| e.message)?;
    let faces: Vec<_> = super::face_triangles_from_legacy(source, &mesh)?
        .into_iter()
        .filter(|(f, _)| *f == face)
        .map(|(_, t)| t)
        .collect();
    let t = faces.first().ok_or("Invalid edit parameters")?;
    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize();
    if faces.iter().any(|t2| {
        let other = (t2[1] - t2[0]).cross(t2[2] - t2[0]).normalize();
        n.dot(other) < 1. - 1e-8 || (t2[0] - t[0]).dot(n).abs() > 1e-7
    }) {
        return Err("This folded face requires edge editing".into());
    }
    Ok(n)
}
pub fn moved_face(
    source: &Element,
    face: super::MassFace,
    at: V,
    distance: f64,
) -> Result<Element, String> {
    let Shape::ConceptMass { spec } = &source.shape else {
        return Err("Element is not a concept mass".into());
    };
    let delta = face_normal(source, face, at)? * distance;
    let mut next = spec.clone();
    if next.deformation.is_empty() {
        next.deformation
            .resize(node_count(spec), VertexOffsets::default());
    }
    let nodes: Vec<_> = match face {
        super::MassFace::Top => (0..node_count(spec)).map(|i| (i, true)).collect(),
        super::MassFace::Bottom => (0..node_count(spec)).map(|i| (i, false)).collect(),
        super::MassFace::Surface(_) => return Err("Invalid concept mass face".into()),
        super::MassFace::Side(index) => edge_nodes(
            spec,
            MassEdge {
                index,
                kind: EdgeKind::Upper,
            },
        )?
        .into_iter()
        .chain(edge_nodes(
            spec,
            MassEdge {
                index,
                kind: EdgeKind::Lower,
            },
        )?)
        .collect(),
    };
    for (i, upper) in nodes {
        let p = if upper {
            &mut next.deformation[i].upper
        } else {
            &mut next.deformation[i].lower
        };
        *p = (V::from_array(*p) + delta).to_array();
    }
    normalize(&mut next);
    next.validate()?;
    let mut e = source.clone();
    e.shape = Shape::ConceptMass { spec: next };
    Ok(e)
}

pub(super) fn interpolate_offsets(
    spec: &ConceptMassSpec,
    index: usize,
    point: Point,
) -> Result<VertexOffsets, String> {
    let contour = spec.contour();
    let mut start = 0;
    for ring in std::iter::once(&contour).chain(&contour.holes) {
        if index < start + ring.points.len() {
            let i = index - start;
            let j = (i + 1) % ring.points.len();
            let a = ring.points[i];
            let b = ring.points[j];
            let mut t = ((point.x - a.x) * (b.x - a.x) + (point.y - a.y) * (b.y - a.y))
                / (a.distance(b).powi(2));
            if let Some(arc) = ring.arcs.get(i).and_then(|a| *a) {
                let (c, sweep) = crate::geometry::arc_center_sweep(a, b, arc)
                    .ok_or("Invalid edit parameters")?;
                let angle = (point.y - c.y).atan2(point.x - c.x) - (a.y - c.y).atan2(a.x - c.x);
                t = if sweep > 0. {
                    angle.rem_euclid(std::f64::consts::TAU) / sweep
                } else {
                    (-angle).rem_euclid(std::f64::consts::TAU) / (-sweep)
                };
            }
            let upper = offsets(spec, index, true)
                .lerp(offsets(spec, start + j, true), t.clamp(0., 1.))
                .to_array();
            let lower = offsets(spec, index, false)
                .lerp(offsets(spec, start + j, false), t.clamp(0., 1.))
                .to_array();
            return Ok(VertexOffsets { upper, lower });
        }
        start += ring.points.len();
    }
    Err("Invalid edit parameters".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Element {
        let mut p = crate::model::Project::default();
        p.add(
            0,
            crate::model::Material::Concrete,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    outline: vec![
                        Point::new(0., 0.),
                        Point::new(8., 0.),
                        Point::new(8., 6.),
                        Point::new(0., 6.),
                    ],
                    height: 6.,
                    ..Default::default()
                },
            },
        );
        p.elements.remove(0)
    }
    #[test]
    fn edge_deformation_legacy_height_keeps_exact_stored_check_value() {
        let mut source = fixture();
        let Shape::ConceptMass { spec } = &mut source.shape else {
            panic!()
        };
        spec.height = 0.85;
        spec.bottom_offset = 6.05;
        assert_eq!(spec.envelope_height().to_bits(), spec.height.to_bits());
        assert_eq!(
            spec.envelope_bottom().to_bits(),
            spec.bottom_offset.to_bits()
        );
        crate::storage::startup_example().validate().unwrap();
    }
    #[test]
    fn edge_deformation_local_upper_horizontal_vertical_volume_bounds_and_history() {
        let source = fixture();
        let edge = MassEdge {
            index: 0,
            kind: EdgeKind::Upper,
        };
        let raised = moved_edge(&source, edge, V::Z * 2.).unwrap();
        let g = super::super::derive(&raised, 3.).unwrap();
        assert!((g.volume_m3 - 336.).abs() < 1e-6);
        assert_eq!(g.bounds[1].z, 11.);
        let Shape::ConceptMass { spec } = &raised.shape else {
            panic!()
        };
        let controls = control_points(spec, 3.);
        assert_eq!(controls[0][0], V::new(0., 0., 3.));
        assert_eq!(controls[0][1], V::new(0., 0., 11.));
        assert_eq!(controls[2][1], V::new(8., 6., 9.));
        let moved = moved_edge(&raised, edge, V::new(0., -2., 0.)).unwrap();
        let g = super::super::derive(&moved, 0.).unwrap();
        assert_eq!(g.bounds[0].y, -2.);
        assert!(g.volume_m3 > 336.);
        let mut e = crate::editor::Editor::new(crate::model::Project::default());
        e.project.next_id = source.id + 1;
        e.project.elements.push(source.clone());
        e.reshape(crate::reshape::ReshapeCommand::MassEdgeMove {
            id: source.id,
            edge,
            delta: V::Z * 2.,
        })
        .unwrap();
        assert_eq!(e.undo.len(), 1);
        assert_eq!(e.project.elements[0], raised);
        e.undo();
        assert_eq!(e.project.elements[0], source);
        e.redo();
        assert_eq!(e.project.elements[0], raised);
        let p: crate::model::Project =
            serde_json::from_slice(&serde_json::to_vec(&e.project).unwrap()).unwrap();
        p.validate().unwrap();
        assert_eq!(p, e.project);
        use crate::model::ModelAdapter;
        let bytes = crate::storage::JsonAdapter.export(&e.project).unwrap();
        let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["schema_version"], 42);
        assert_eq!(
            crate::storage::JsonAdapter.import(&bytes).unwrap(),
            e.project
        );
        json["schema_version"] = serde_json::json!(9);
        assert!(
            crate::storage::JsonAdapter
                .import(&serde_json::to_vec(&json).unwrap())
                .is_err()
        );
        assert!(moved_edge(&source, edge, V::Z * -7.).is_err());
        assert!(moved_edge(&source, edge, V::new(0., 20., 0.)).is_err());
        assert!(moved_edge(&source, edge, V::splat(f64::NAN)).is_err());
    }
    #[test]
    fn edge_deformation_insertion_offset_preserve_local_edits_and_legacy_roundtrip() {
        let source = fixture();
        let raised = moved_edge(
            &source,
            MassEdge {
                index: 0,
                kind: EdgeKind::Upper,
            },
            V::Z * 2.,
        )
        .unwrap();
        let Shape::ConceptMass { spec } = &raised.shape else {
            panic!()
        };
        assert_eq!(spec.deformation.len(), 4);
        let spec = super::super::changed_footprint(
            &raised,
            0,
            &crate::slab_geometry::SlabChange::InsertNode,
            Point::new(4., 0.),
            Point::new(4., 0.),
        )
        .unwrap();
        assert_eq!(spec.deformation.len(), 5);
        assert_eq!(control_points(&spec, 0.)[1][1].z, 8.);
        let mut inserted = raised.clone();
        inserted.shape = Shape::ConceptMass { spec };
        let pushed = super::super::pushed_face(
            &inserted,
            super::super::MassFace::Side(0),
            V::new(2., 0., 4.),
            0.5,
        )
        .unwrap();
        super::super::derive(&pushed, 0.).unwrap();
        let legacy = serde_json::to_value(&source).unwrap();
        assert!(legacy["shape"]["spec"].get("deformation").is_none());
        assert_eq!(serde_json::from_value::<Element>(legacy).unwrap(), source);
    }
}

pub fn edge_segments(spec: &ConceptMassSpec, base: f64) -> Vec<(MassEdge, [V; 2])> {
    if let Some(p) = &spec.polyhedron {
        return p
            .edges()
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(index, [a, b])| {
                (
                    MassEdge {
                        index,
                        kind: EdgeKind::Surface,
                    },
                    [
                        V::from_array(p.vertices[a]) + V::Z * base,
                        V::from_array(p.vertices[b]) + V::Z * base,
                    ],
                )
            })
            .collect();
    }
    let contour = spec.contour();
    let mut start = 0;
    let mut result = vec![];
    for ring in std::iter::once(&contour).chain(&contour.holes) {
        for (i, &a) in ring.points.iter().enumerate() {
            let j = (i + 1) % ring.points.len();
            let b = ring.points[j];
            let path = source_edge_path(a, b, ring.arcs.get(i).and_then(|a| *a));
            for upper in [true, false] {
                let z = base + spec.bottom_offset + if upper { spec.height } else { 0. };
                let points: Vec<_> = path
                    .iter()
                    .enumerate()
                    .map(|(k, p)| {
                        V::new(p.x, p.y, z)
                            + offsets(spec, start + i, upper).lerp(
                                offsets(spec, start + j, upper),
                                k as f64 / (path.len() - 1) as f64,
                            )
                    })
                    .collect();
                let edge = MassEdge {
                    index: start + i,
                    kind: if upper {
                        EdgeKind::Upper
                    } else {
                        EdgeKind::Lower
                    },
                };
                result.extend(points.windows(2).map(|p| (edge, [p[0], p[1]])));
            }
        }
        start += ring.points.len();
    }
    result.extend(
        control_points(spec, base)
            .into_iter()
            .enumerate()
            .map(|(index, p)| {
                (
                    MassEdge {
                        index,
                        kind: EdgeKind::Vertical,
                    },
                    p,
                )
            }),
    );
    result
}

#[cfg(test)]
mod additional_tests {
    use super::*;
    #[test]
    fn edge_deformation_holes_curves_lower_vertical_clip_and_nonplanar_folds() {
        let mut p = crate::model::Project::default();
        p.add(
            0,
            crate::model::Material::Concrete,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    outline: vec![
                        Point::new(0., 0.),
                        Point::new(8., 0.),
                        Point::new(8., 6.),
                        Point::new(0., 6.),
                    ],
                    holes: vec![vec![
                        Point::new(2., 2.),
                        Point::new(4., 2.),
                        Point::new(4., 4.),
                        Point::new(2., 4.),
                    ]],
                    arcs: vec![
                        Some(ArcSegment {
                            radius: 5.,
                            clockwise: false,
                            large_arc: false,
                        }),
                        None,
                        None,
                        None,
                    ],
                    height: 6.,
                    bottom_offset: 1.,
                    ..Default::default()
                },
            },
        );
        let source = p.elements.remove(0);
        let changed = moved_edge(
            &source,
            MassEdge {
                index: 1,
                kind: EdgeKind::Upper,
            },
            V::Z,
        )
        .unwrap();
        let g = super::super::derive(&changed, 0.).unwrap();
        assert!(g.volume_m3 > 0.);
        assert!(g.edges.len() > 0);
        let boundary = vec![
            Point::new(-10., -10.),
            Point::new(20., -10.),
            Point::new(20., 20.),
            Point::new(-10., 20.),
        ];
        let clip = g.clipped(&boundary, Some((2., 6.))).unwrap();
        assert!(clip.metrics.unwrap().signed_volume_m3 > 0.);
        let changed = moved_edge(
            &changed,
            MassEdge {
                index: 0,
                kind: EdgeKind::Lower,
            },
            V::Z * 0.25,
        )
        .unwrap();
        let changed = moved_edge(
            &changed,
            MassEdge {
                index: 3,
                kind: EdgeKind::Vertical,
            },
            V::new(-0.5, 0., 0.),
        )
        .unwrap();
        let g = super::super::derive(&changed, 0.).unwrap();
        assert!(g.volume_m3 > 0.);
    }
    #[test]
    #[ignore = "requires the protected current project input and explicit element id"]
    fn edge_deformation_current_project_probe() {
        let path = std::env::var("OPENARCHI_EDGE_TEST_INPUT").unwrap();
        let id: u64 = std::env::var("OPENARCHI_EDGE_TEST_ID")
            .unwrap()
            .parse()
            .unwrap();
        let project: crate::model::Project = crate::model::ModelAdapter::import(
            &crate::storage::JsonAdapter,
            &std::fs::read(path).unwrap(),
        )
        .unwrap();
        let source = project.elements.iter().find(|e| e.id == id).unwrap();
        let started = std::time::Instant::now();
        let raised = moved_edge(
            source,
            MassEdge {
                index: 1,
                kind: EdgeKind::Upper,
            },
            V::Z * 1.5,
        )
        .unwrap();
        let source_time = started.elapsed();
        let moved = moved_edge(
            &raised,
            MassEdge {
                index: 1,
                kind: EdgeKind::Upper,
            },
            V::new(0., -0.5, 0.),
        )
        .unwrap();
        let g = super::super::derive(&moved, project.elevation(source.story)).unwrap();
        let mut candidate = project.clone();
        *candidate.elements.iter_mut().find(|e| e.id == id).unwrap() = moved;
        candidate.validate().unwrap();
        println!(
            "edge candidate {:?}; complete {:?}; triangles={}",
            source_time,
            started.elapsed(),
            g.triangles().count()
        );
        assert!(g.volume_m3 > 0.);
    }
}

pub fn moved_vertex(
    source: &Element,
    index: usize,
    upper: bool,
    delta: V,
) -> Result<Element, String> {
    let Shape::ConceptMass { spec } = &source.shape else {
        return Err("Element is not a concept mass".into());
    };
    if spec.polyhedron.is_some() {
        return super::surface::move_vertex(source, index, delta);
    }
    if index >= node_count(spec) || !delta.is_finite() {
        return Err("Invalid edit parameters".into());
    }
    let mut next = spec.clone();
    if next.deformation.is_empty() {
        next.deformation
            .resize(node_count(spec), VertexOffsets::default());
    }
    let at = if upper {
        &mut next.deformation[index].upper
    } else {
        &mut next.deformation[index].lower
    };
    *at = (V::from_array(*at) + delta).to_array();
    normalize(&mut next);
    if let Err(error) = next.validate() {
        let point = control_points(spec, 0.)[index][usize::from(upper)];
        return super::surface::collapsed_legacy_points(source, &[point], delta)?.ok_or(error);
    }
    let mut result = source.clone();
    result.shape = Shape::ConceptMass { spec: next };
    Ok(result)
}
/// Insert in the reference edge at its physical station, then place the selected
/// endpoint at the actual 3D cursor. Existing endpoint displacements are retained.
pub fn inserted_edge_node(source: &Element, edge: MassEdge, point: V) -> Result<Element, String> {
    if matches!(&source.shape,Shape::ConceptMass{spec} if spec.polyhedron.is_some()) {
        return super::surface::insert_vertex(source, edge.index, point);
    }
    let Shape::ConceptMass { spec } = &source.shape else {
        return Err("Element is not a concept mass".into());
    };
    if edge.kind == EdgeKind::Vertical || !point.is_finite() {
        return Err("This contour operation cannot preserve the local edge edits".into());
    }
    let upper = edge.kind == EdgeKind::Upper;
    let segments: Vec<_> = edge_segments(spec, 0.)
        .into_iter()
        .filter(|(e, _)| *e == edge)
        .map(|(_, p)| p)
        .collect();
    let (index, t, _) = segments
        .iter()
        .enumerate()
        .map(|(i, [a, b])| {
            let d = *b - *a;
            let t = ((point - *a).dot(d) / d.length_squared()).clamp(0., 1.);
            (i, t, point.distance(*a + d * t))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .ok_or("Invalid edit parameters")?;
    let station = (index as f64 + t) / segments.len() as f64;
    let contour = spec.contour();
    let mut start = 0;
    let mut reference = None;
    let mut arc = false;
    for ring in std::iter::once(&contour).chain(&contour.holes) {
        if edge.index < start + ring.points.len() {
            let i = edge.index - start;
            let a = ring.points[i];
            let b = ring.points[(i + 1) % ring.points.len()];
            let mut q = Point::new(a.x + (b.x - a.x) * station, a.y + (b.y - a.y) * station);
            if let Some(segment) = ring.arcs.get(i).and_then(|a| *a) {
                let (c, sweep) = crate::geometry::arc_center_sweep(a, b, segment)
                    .ok_or("Invalid edit parameters")?;
                let angle = (a.y - c.y).atan2(a.x - c.x) + sweep * station;
                q = Point::new(
                    c.x + segment.radius * angle.cos(),
                    c.y + segment.radius * angle.sin(),
                );
                arc = true;
            }
            reference = Some(q);
            break;
        }
        start += ring.points.len();
    }
    let reference = reference.ok_or("Invalid edit parameters")?;
    let mut next = super::changed_footprint(
        source,
        edge.index,
        if arc {
            &crate::slab_geometry::SlabChange::InsertArcNode
        } else {
            &crate::slab_geometry::SlabChange::InsertNode
        },
        reference,
        reference,
    )?;
    if next.deformation.is_empty() {
        next.deformation
            .resize(node_count(&next), VertexOffsets::default());
    }
    let i = edge.index + 1;
    let actual = control_points(&next, 0.)[i][usize::from(upper)];
    let at = if upper {
        &mut next.deformation[i].upper
    } else {
        &mut next.deformation[i].lower
    };
    *at = (V::from_array(*at) + point - actual).to_array();
    normalize(&mut next);
    next.validate()?;
    let mut result = source.clone();
    result.shape = Shape::ConceptMass { spec: next };
    Ok(result)
}

#[cfg(test)]
mod continuing_tests {
    use super::*;
    #[test]
    fn edge_deformation_insert_on_actual_moved_edge_then_node_move_and_push() {
        let mut p = crate::model::Project::default();
        p.add(
            0,
            crate::model::Material::Concrete,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    outline: vec![
                        Point::new(0., 0.),
                        Point::new(8., 0.),
                        Point::new(8., 6.),
                        Point::new(0., 6.),
                    ],
                    height: 6.,
                    ..Default::default()
                },
            },
        );
        let source = p.elements.remove(0);
        let edge = MassEdge {
            index: 0,
            kind: EdgeKind::Upper,
        };
        let raised = moved_edge(&source, edge, V::new(0., -1., 2.)).unwrap();
        let inserted = inserted_edge_node(&raised, edge, V::new(4., -1., 8.)).unwrap();
        let Shape::ConceptMass { spec } = &inserted.shape else {
            panic!()
        };
        let nodes = control_points(spec, 0.);
        assert_eq!(nodes.len(), 5);
        assert!(nodes[1][1].distance(V::new(4., -1., 8.)) < 1e-7);
        assert!(nodes[1][0].distance(V::new(4., 0., 0.)) < 1e-7);
        let moved = moved_vertex(&inserted, 1, true, V::new(0., -0.5, 0.)).unwrap();
        let g = super::super::derive(&moved, 0.).unwrap();
        assert!(g.volume_m3 > 0.);
        assert_eq!(
            face_normal(&moved, super::super::MassFace::Top, V::ZERO).unwrap_err(),
            "This folded face requires edge editing"
        );
        let (face, tri) = super::super::face_triangles(&moved, 0.)
            .unwrap()
            .into_iter()
            .find(|(f, _)| matches!(f, super::super::MassFace::Surface(_)))
            .expect("individual folded patches remain editable");
        let part = super::super::pushed_face(&moved, face, tri[0], 0.01).unwrap();
        super::super::derive(&part, 0.).unwrap();
        let pushed = super::super::pushed_face(
            &inserted,
            super::super::MassFace::Side(0),
            V::new(2., -0.75, 4.),
            0.1,
        )
        .unwrap();
        super::super::derive(&pushed, 0.).unwrap();
    }
    #[test]
    fn edge_deformation_triangle_contact_is_allowed_but_crossing_or_overlap_is_rejected() {
        let a = [V::new(0., 0., 0.), V::new(2., 0., 0.), V::new(0., 2., 0.)];
        assert!(!collide(
            a,
            [V::new(2., 0., 0.), V::new(2., 2., 0.), V::new(0., 2., 0.)]
        ));
        assert!(collide(a, a));
        assert!(collide(
            a,
            [
                V::new(0.5, 0.5, -1.),
                V::new(0.5, 0.5, 1.),
                V::new(1.5, 0.5, 0.)
            ]
        ));
    }
}

/// Canonical reference planes follow the actual envelope extents. This keeps
/// stored height/bottom meaningful to existing typed readers without flattening
/// any local edit; displacements continue to describe each physical endpoint.
pub(super) fn normalize(spec: &mut ConceptMassSpec) {
    if spec.deformation.is_empty() {
        return;
    }
    let points = control_points(spec, 0.);
    let min = points
        .iter()
        .flatten()
        .map(|p| p.z)
        .fold(f64::INFINITY, f64::min);
    let max = points
        .iter()
        .flatten()
        .map(|p| p.z)
        .fold(f64::NEG_INFINITY, f64::max);
    let old_bottom = spec.bottom_offset;
    let old_upper = old_bottom + spec.height;
    for offset in &mut spec.deformation {
        offset.lower[2] += old_bottom - min;
        offset.upper[2] += old_upper - max;
        for value in offset.lower.iter_mut().chain(&mut offset.upper) {
            if value.abs() < 1e-10 {
                *value = 0.;
            }
        }
    }
    spec.bottom_offset = min;
    spec.height = max - min;
    if spec
        .deformation
        .iter()
        .all(|o| *o == VertexOffsets::default())
    {
        spec.deformation.clear();
    }
}

/// Physical upper/lower boundaries in plan. Encoded nodes and edges keep the
/// selected layer, so a projected overhang is never edited at its old rest edge.
pub fn plan_hits(
    spec: &ConceptMassSpec,
    point: Point,
    tolerance: f64,
) -> Vec<(f64, Option<usize>, Option<usize>)> {
    let n = node_count(spec);
    let mut hits = vec![];
    for (i, pair) in control_points(spec, 0.).iter().enumerate() {
        for upper in [true, false] {
            let p = pair[usize::from(upper)];
            let distance = point.distance(Point::new(p.x, p.y));
            if distance <= tolerance {
                hits.push((distance, Some(i + if upper { 0 } else { n }), None));
            }
        }
    }
    for (edge, [a, b]) in edge_segments(spec, 0.) {
        if edge.kind == EdgeKind::Vertical || (a.truncate() - b.truncate()).length() < 1e-9 {
            continue;
        }
        let distance =
            crate::geometry::segment_distance(point, Point::new(a.x, a.y), Point::new(b.x, b.y));
        if distance <= tolerance {
            hits.push((distance, None, Some(edge_id(spec, edge))));
        }
    }
    hits
}
pub fn plan_anchor(
    spec: &ConceptMassSpec,
    node: Option<usize>,
    edge: Option<usize>,
    point: Point,
) -> Option<(Option<usize>, Option<MassEdge>, bool, V)> {
    let n = node_count(spec);
    if let Some(id) = node {
        if n == 0 || id >= 2 * n {
            return None;
        }
        let i = id % n;
        let upper = id < n;
        return Some((
            Some(i),
            None,
            upper,
            control_points(spec, 0.).get(i)?[usize::from(upper)],
        ));
    }
    let edge = edge_from_id(spec, edge?)?;
    edge_segments(spec, 0.)
        .into_iter()
        .filter(|(e, _)| *e == edge)
        .filter_map(|(_, [a, b])| {
            let d = b - a;
            let len = d.x * d.x + d.y * d.y;
            if len < 1e-18 {
                return None;
            }
            let t = (((point.x - a.x) * d.x + (point.y - a.y) * d.y) / len).clamp(0., 1.);
            let q = a + d * t;
            Some((point.distance(Point::new(q.x, q.y)), q))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| (None, Some(edge), edge.kind == EdgeKind::Upper, p))
}

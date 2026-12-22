//! Display-only half-space clipping shared by drawing and ray queries.
//!
//! The source mesh is borrowed and never edited. Caps are triangulated from
//! actual slice boundaries, including holes and disconnected components. An
//! open or ambiguous slice is an error, never a guessed convex cap.
use crate::{cutaway::CuttingPlane, derived_geometry::SurfaceMesh};
use glam::{DVec2, DVec3};
use std::collections::{BTreeMap, BTreeSet};

const EPS: f64 = crate::precision::GeometryContext::TOPOLOGY.clip_plane_distance_m;
const MERGE: f64 = crate::precision::GeometryContext::TOPOLOGY.clip_vertex_merge_m;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceOrigin {
    Input(usize),
    Cap(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClippedTriangle {
    pub points: [DVec3; 3],
    pub source: SurfaceOrigin,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CutawayMesh {
    pub triangles: Vec<ClippedTriangle>,
    /// Authored edges and cut outlines only; cap tessellation is not an edge.
    pub edges: Vec<[DVec3; 2]>,
    /// Exactly parallel to `edges`. Input indices address `SurfaceMesh::edges`,
    /// while cap identities address the plane which created that cut outline.
    pub edge_sources: Vec<SurfaceOrigin>,
}

impl CutawayMesh {
    pub fn surface_mesh(&self) -> SurfaceMesh {
        SurfaceMesh {
            triangles: self.triangles.iter().map(|t| t.points).collect(),
            edges: self.edges.clone(),
        }
    }
}

#[derive(Clone, Copy)]
struct Plane {
    id: u64,
    normal: DVec3,
    reference: DVec3,
    local_offset: f64,
}
impl Plane {
    fn new(value: &CuttingPlane, reference: DVec3) -> Result<Self, String> {
        let normal = DVec3::from_array(value.normal);
        let length = normal.length();
        if !normal.is_finite() || !length.is_finite() || length < 1e-12 {
            return Err("Cutting plane has an invalid normal".into());
        }
        if !value.offset_m.is_finite() {
            return Err("Cutting plane offset is not finite".into());
        }
        let normal = normal / length;
        let local_offset = value.offset_m / length - normal.dot(reference);
        if !local_offset.is_finite() {
            return Err("Cutaway plane exceeds the numeric coordinate range".into());
        }
        Ok(Self {
            id: value.id,
            normal,
            reference,
            local_offset,
        })
    }
    fn distance(self, p: DVec3) -> f64 {
        self.normal.dot(p - self.reference) - self.local_offset
    }
    fn project(self, p: DVec3) -> DVec3 {
        p - self.normal * self.distance(p)
    }
    fn snap(self, p: DVec3) -> DVec3 {
        if self.distance(p).abs() <= EPS {
            self.project(p)
        } else {
            p
        }
    }
    fn crossing(self, mut a: DVec3, mut b: DVec3) -> DVec3 {
        // Reversing an edge must retain the identical interpolation order.
        if point_key(a) > point_key(b) {
            std::mem::swap(&mut a, &mut b);
        }
        let da = self.distance(a);
        let db = self.distance(b);
        if da.abs() <= EPS {
            return self.project(a);
        }
        if db.abs() <= EPS {
            return self.project(b);
        }
        self.project(a + (b - a) * (da / (da - db)))
    }
}

fn point_key(p: DVec3) -> [u64; 3] {
    p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() })
}

fn clip_triangle(points: [DVec3; 3], plane: Plane) -> Vec<[DVec3; 3]> {
    let mut polygon = Vec::with_capacity(4);
    for i in 0..3 {
        let a = plane.snap(points[i]);
        let b = plane.snap(points[(i + 1) % 3]);
        let a_inside = plane.distance(a) <= EPS;
        let b_inside = plane.distance(b) <= EPS;
        if a_inside {
            polygon.push(a);
        }
        if a_inside != b_inside {
            polygon.push(plane.crossing(a, b));
        }
    }
    polygon.dedup_by(|a, b| a.distance_squared(*b) <= MERGE * MERGE);
    if polygon.len() > 1 && polygon[0].distance_squared(*polygon.last().unwrap()) <= MERGE * MERGE {
        polygon.pop();
    }
    (1..polygon.len().saturating_sub(1))
        .filter_map(|i| {
            let triangle = [polygon[0], polygon[i], polygon[i + 1]];
            ((triangle[1] - triangle[0])
                .cross(triangle[2] - triangle[0])
                .length_squared()
                > MERGE.powi(4))
            .then_some(triangle)
        })
        .collect()
}

fn clip_segment([mut a, mut b]: [DVec3; 2], plane: Plane) -> Option<[DVec3; 2]> {
    a = plane.snap(a);
    b = plane.snap(b);
    let ia = plane.distance(a) <= EPS;
    let ib = plane.distance(b) <= EPS;
    if !ia && !ib {
        return None;
    }
    if ia != ib {
        let crossing = plane.crossing(a, b);
        if ia {
            b = crossing;
        } else {
            a = crossing;
        }
    }
    (a.distance_squared(b) > MERGE * MERGE).then_some([a, b])
}

#[derive(Clone, Copy)]
struct Frame {
    origin: DVec3,
    u: DVec3,
    v: DVec3,
}
impl Frame {
    fn new(origin: DVec3, normal: DVec3) -> Self {
        let abs = normal.abs();
        let axis = if abs.x <= abs.y && abs.x <= abs.z {
            DVec3::X
        } else if abs.y <= abs.z {
            DVec3::Y
        } else {
            DVec3::Z
        };
        let u = normal.cross(axis).normalize();
        Self {
            origin,
            u,
            v: normal.cross(u),
        }
    }
    fn project(self, p: DVec3) -> DVec2 {
        let p = p - self.origin;
        DVec2::new(p.dot(self.u), p.dot(self.v))
    }
}

#[derive(Default)]
struct PlanePoints {
    points: Vec<DVec2>,
    buckets: BTreeMap<[i64; 2], Vec<usize>>,
}
impl PlanePoints {
    fn insert(&mut self, p: DVec2) -> Result<usize, String> {
        let scaled = p / MERGE;
        if scaled.abs().max_element() >= (i64::MAX - 4) as f64 {
            return Err("Cutaway slice exceeds the topology coordinate range".into());
        }
        let bucket = [scaled.x.floor() as i64, scaled.y.floor() as i64];
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(indices) = self.buckets.get(&[bucket[0] + dx, bucket[1] + dy]) {
                    for &index in indices {
                        if self.points[index].distance_squared(p) <= MERGE * MERGE {
                            return Ok(index);
                        }
                    }
                }
            }
        }
        let index = self.points.len();
        self.points.push(p);
        self.buckets.entry(bucket).or_default().push(index);
        Ok(index)
    }
}

fn signed_area(ring: &[usize], points: &[DVec2]) -> f64 {
    (0..ring.len())
        .map(|i| points[ring[i]].perp_dot(points[ring[(i + 1) % ring.len()]]))
        .sum::<f64>()
        * 0.5
}

fn polygon(ring: &[usize], points: &[DVec2]) -> geo::Polygon<f64> {
    let mut coordinates: Vec<_> = ring
        .iter()
        .map(|&i| geo::Coord {
            x: points[i].x,
            y: points[i].y,
        })
        .collect();
    coordinates.push(coordinates[0]);
    geo::Polygon::new(geo::LineString::new(coordinates), Vec::new())
}

fn weld_cut_vertices(mesh: &mut CutawayMesh, plane: Plane) -> Result<(), String> {
    let Some(origin) = mesh
        .triangles
        .iter()
        .flat_map(|t| t.points)
        .find(|&p| plane.distance(p).abs() <= EPS * 2.)
    else {
        return Ok(());
    };
    let frame = Frame::new(origin, plane.normal);
    let mut points = PlanePoints::default();
    let mut world = Vec::new();
    for point in mesh
        .triangles
        .iter_mut()
        .flat_map(|t| t.points.iter_mut())
        .chain(mesh.edges.iter_mut().flatten())
    {
        if plane.distance(*point).abs() <= EPS * 2. {
            let index = points.insert(frame.project(*point))?;
            if index == world.len() {
                world.push(*point);
            }
            *point = world[index];
        }
    }
    mesh.triangles.retain(|t| {
        (t.points[1] - t.points[0])
            .cross(t.points[2] - t.points[0])
            .length_squared()
            > MERGE.powi(4)
    });
    (mesh.edges, mesh.edge_sources) = mesh
        .edges
        .drain(..)
        .zip(mesh.edge_sources.drain(..))
        .filter(|([a, b], _)| a.distance_squared(*b) > MERGE * MERGE)
        .unzip();
    Ok(())
}

fn slice_boundary(
    triangles: &[ClippedTriangle],
    plane: Plane,
) -> Result<(Vec<DVec2>, Vec<DVec3>, Vec<[usize; 2]>, Vec<i32>), String> {
    use rstar::{AABB, RTree, primitives::GeomWithData};
    let segments: Vec<_> = triangles
        .iter()
        .flat_map(|t| {
            (0..3).filter_map(move |i| {
                let [a, b] = [t.points[i], t.points[(i + 1) % 3]];
                (plane.distance(a).abs() <= EPS * 2.
                    && plane.distance(b).abs() <= EPS * 2.
                    && a.distance_squared(b) > MERGE * MERGE)
                    .then_some([a, b])
            })
        })
        .collect();
    let frame = Frame::new(
        segments
            .first()
            .map_or_else(|| plane.project(plane.reference), |s| s[0]),
        plane.normal,
    );
    let mut points = PlanePoints::default();
    let mut world = Vec::new();
    let mut indexed = Vec::with_capacity(segments.len());
    for [a, b] in segments {
        let mut edge = [0; 2];
        for (index, p) in [a, b].into_iter().enumerate() {
            edge[index] = points.insert(frame.project(p))?;
            if edge[index] == world.len() {
                world.push(p);
            }
        }
        if edge[0] != edge[1] {
            indexed.push(edge);
        }
    }
    let tree = RTree::bulk_load(
        points
            .points
            .iter()
            .enumerate()
            .map(|(i, p)| GeomWithData::new(p.to_array(), i))
            .collect(),
    );
    let mut counts = BTreeMap::<[usize; 2], (usize, i32)>::new();
    // Split collinear edges at every actual slice vertex. Adjacent source
    // faces can have different tessellation, so raw endpoint equality is not
    // sufficient to cancel their shared edge.
    for [a, b] in indexed {
        let start = points.points[a];
        let end = points.points[b];
        let delta = end - start;
        let length2 = delta.length_squared();
        let envelope = AABB::from_corners(
            (start.min(end) - DVec2::splat(MERGE)).to_array(),
            (start.max(end) + DVec2::splat(MERGE)).to_array(),
        );
        let mut divisions = vec![(0., a), (1., b)];
        for candidate in tree.locate_in_envelope_intersecting(&envelope) {
            let i = candidate.data;
            if i == a || i == b {
                continue;
            }
            let q = points.points[i] - start;
            let t = q.dot(delta) / length2;
            if t > 0. && t < 1. && (q - delta * t).length_squared() <= MERGE * MERGE {
                divisions.push((t, i));
            }
        }
        divisions.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for pair in divisions.windows(2) {
            let mut edge = [pair[0].1, pair[1].1];
            if edge[0] != edge[1] {
                let sign = if edge[0] < edge[1] { 1 } else { -1 };
                edge.sort();
                let count = counts.entry(edge).or_default();
                count.0 += 1;
                count.1 += sign;
            }
        }
    }
    let mut edges = Vec::new();
    let mut directions = Vec::new();
    for (edge, (count, direction)) in counts {
        if direction.abs() > 1 {
            return Err("Cutaway slice has overlapping material boundaries".into());
        }
        if count % 2 == 1 {
            if direction.abs() != 1 {
                return Err("Cutaway slice has overlapping material boundaries".into());
            }
            edges.push(edge);
            directions.push(direction);
        }
    }
    Ok((points.points, world, edges, directions))
}

fn boundary_rings(points: &[DVec2], edges: &[[usize; 2]]) -> Result<Vec<Vec<usize>>, String> {
    // A self-crossing slice is not a valid closed region. Do not let Earcut
    // silently choose a fill rule for overlapping or non-manifold input.
    for (i, &[a, b]) in edges.iter().enumerate() {
        for &[c, d] in &edges[i + 1..] {
            if [a, b].iter().any(|i| *i == c || *i == d) {
                continue;
            }
            let [a, b, c, d] = [a, b, c, d].map(|i| points[i]);
            if a.min(b).x > c.max(d).x + MERGE
                || c.min(d).x > a.max(b).x + MERGE
                || a.min(b).y > c.max(d).y + MERGE
                || c.min(d).y > a.max(b).y + MERGE
            {
                continue;
            }
            let ab = b - a;
            let cd = d - c;
            let side = |edge: DVec2, p: DVec2| edge.perp_dot(p) / edge.length();
            let [s0, s1, s2, s3] = [
                side(ab, c - a),
                side(ab, d - a),
                side(cd, a - c),
                side(cd, b - c),
            ];
            let opposite = |x: f64, y: f64| (x > MERGE && y < -MERGE) || (y > MERGE && x < -MERGE);
            if opposite(s0, s1) && opposite(s2, s3) {
                return Err("Cutaway slice boundary intersects itself".into());
            }
        }
    }
    let mut adjacency = vec![Vec::new(); points.len()];
    for &[a, b] in edges {
        adjacency[a].push(b);
        adjacency[b].push(a);
    }
    for (i, neighbors) in adjacency.iter_mut().enumerate() {
        if neighbors.len() % 2 != 0 {
            return Err("Cannot close an open cutaway slice boundary".into());
        }
        neighbors.sort_by(|&a, &b| {
            let a = points[a] - points[i];
            let b = points[b] - points[i];
            a.y.atan2(a.x).total_cmp(&b.y.atan2(b.x))
        });
    }
    let mut visited = BTreeSet::new();
    let mut rings = Vec::new();
    // Traverse the planar half-edge graph with the bounded face to the left.
    // This also separates components which touch at one vertex (degree four),
    // instead of joining them with an artificial diagonal.
    for &[a, b] in edges {
        for start in [(a, b), (b, a)] {
            if visited.contains(&start) {
                continue;
            }
            let mut current = start;
            let mut ring = Vec::new();
            loop {
                if !visited.insert(current) {
                    if current == start {
                        break;
                    }
                    return Err("Cutaway slice boundary is ambiguous".into());
                }
                ring.push(current.0);
                let neighbors = &adjacency[current.1];
                let reverse = neighbors
                    .iter()
                    .position(|&i| i == current.0)
                    .ok_or("Cutaway boundary edge is missing its reverse")?;
                let next = neighbors[(reverse + neighbors.len() - 1) % neighbors.len()];
                current = (current.1, next);
                if ring.len() > edges.len() * 2 {
                    return Err("Cutaway boundary traversal did not close".into());
                }
            }
            if ring.len() >= 3 && signed_area(&ring, points) > MERGE * MERGE {
                rings.push(ring);
            }
        }
    }
    if !edges.is_empty() && rings.is_empty() {
        return Err("Cutaway slice has no bounded interior".into());
    }
    Ok(rings)
}

fn caps(
    triangles: &[ClippedTriangle],
    plane: Plane,
) -> Result<(Vec<ClippedTriangle>, Vec<[DVec3; 2]>), String> {
    use geo::Contains;
    let (points, world, edges, directions) = slice_boundary(triangles, plane)?;
    let coordinate_key = |p: DVec2| p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() });
    let original_points: BTreeMap<_, _> = points
        .iter()
        .enumerate()
        .map(|(i, &p)| (coordinate_key(p), world[i]))
        .collect();
    let rings = boundary_rings(&points, &edges)?;
    let polygons: Vec<_> = rings.iter().map(|r| polygon(r, &points)).collect();
    let areas: Vec<_> = rings.iter().map(|r| signed_area(r, &points)).collect();
    let mut parents = vec![None; rings.len()];
    for i in 0..rings.len() {
        parents[i] = (0..rings.len())
            .filter(|&j| {
                areas[j] > areas[i]
                    && rings[i]
                        .iter()
                        .any(|&k| polygons[j].contains(&geo::Point::new(points[k].x, points[k].y)))
            })
            .min_by(|&a, &b| areas[a].total_cmp(&areas[b]));
    }
    let depth = |mut i: usize| {
        let mut depth = 0;
        while let Some(parent) = parents[i] {
            depth += 1;
            i = parent;
        }
        depth
    };
    let directions: BTreeMap<_, _> = edges.iter().copied().zip(directions).collect();
    for (i, ring) in rings.iter().enumerate() {
        // Induced source boundary orientation is opposite the new cap. A
        // nested outward-positive solid has the same direction as its outer
        // shell; it must never be silently interpreted as a negative void.
        let expected = if depth(i) % 2 == 0 { -1 } else { 1 };
        for j in 0..ring.len() {
            let a = ring[j];
            let b = ring[(j + 1) % ring.len()];
            let (edge, sign) = if a < b { ([a, b], 1) } else { ([b, a], -1) };
            if directions[&edge] * sign != expected {
                return Err("Cutaway slice has overlapping or inverted material shells; clip independent solids separately".into());
            }
        }
    }
    let mut result = Vec::new();
    for (i, poly) in polygons.iter().enumerate() {
        if depth(i) % 2 != 0 {
            continue;
        }
        let holes = polygons
            .iter()
            .enumerate()
            .filter(|(j, _)| parents[*j] == Some(i))
            .map(|(_, p)| p.exterior().clone())
            .collect();
        let poly = geo::Polygon::new(poly.exterior().clone(), holes);
        let expected_area = areas[i]
            - (0..rings.len())
                .filter(|&j| parents[j] == Some(i))
                .map(|j| areas[j])
                .sum::<f64>();
        let mut cap_area = 0.;
        for t in crate::derived_geometry::triangulate_with_boundary(&poly) {
            let mut local = t.map(|p| DVec2::new(p.x, p.y));
            let double_area = (local[1] - local[0]).perp_dot(local[2] - local[0]);
            if double_area.abs() <= MERGE * MERGE {
                continue;
            }
            if double_area < 0. {
                local.swap(1, 2);
            }
            cap_area += double_area.abs() * 0.5;
            let [Some(a), Some(b), Some(c)] =
                local.map(|p| original_points.get(&coordinate_key(p)).copied())
            else {
                return Err("Cutaway triangulation introduced an untracked boundary vertex".into());
            };
            result.push(ClippedTriangle {
                // Earcut references only supplied ring nodes. Reuse their
                // exact world coordinates instead of unprojecting, which can
                // introduce last-bit cracks along an oblique cut.
                points: [a, b, c],
                source: SurfaceOrigin::Cap(plane.id),
            });
        }
        if (cap_area - expected_area).abs() > 1e-8 + expected_area.abs() * 1e-10 {
            return Err("Cutaway cap triangulation does not cover its slice boundary".into());
        }
    }
    Ok((
        result,
        edges
            .into_iter()
            .map(|[a, b]| [world[a], world[b]])
            .collect(),
    ))
}

/// Conform existing triangle edges to the slice's explicit vertices. Shared
/// prism adapters can use a different triangulation on either side of a cap;
/// keeping the same occupied area alone would leave T-junctions in that case.
/// Only existing edge nodes are inserted. Face provenance and winding survive.
fn conform_surface_edges(mesh: &mut CutawayMesh) {
    use rstar::{AABB, RTree, primitives::GeomWithData};
    let points: BTreeMap<_, _> = mesh
        .triangles
        .iter()
        .flat_map(|t| t.points)
        .map(|p| (point_key(p), p))
        .collect();
    let tree = RTree::bulk_load(
        points
            .values()
            .map(|&p| GeomWithData::new(p.to_array(), p))
            .collect(),
    );
    let mut divisions = BTreeMap::new();
    let mut triangles = Vec::with_capacity(mesh.triangles.len());
    for triangle in mesh.triangles.drain(..) {
        let mut boundary = Vec::new();
        for i in 0..3 {
            let a = triangle.points[i];
            let b = triangle.points[(i + 1) % 3];
            let ka = point_key(a);
            let kb = point_key(b);
            let key = if ka <= kb { (ka, kb) } else { (kb, ka) };
            let split = divisions.entry(key).or_insert_with(|| {
                let a = points[&key.0];
                let b = points[&key.1];
                let delta = b - a;
                let length2 = delta.length_squared();
                let envelope = AABB::from_corners(
                    (a.min(b) - DVec3::splat(MERGE)).to_array(),
                    (a.max(b) + DVec3::splat(MERGE)).to_array(),
                );
                let mut split = Vec::new();
                for point in tree.locate_in_envelope_intersecting(&envelope) {
                    let p = point.data;
                    if point_key(p) == key.0 || point_key(p) == key.1 {
                        continue;
                    }
                    let t = (p - a).dot(delta) / length2;
                    if t > 0. && t < 1. && (p - a - delta * t).length_squared() <= MERGE * MERGE {
                        split.push((t, p));
                    }
                }
                split.sort_by(|a, b| a.0.total_cmp(&b.0));
                split.into_iter().map(|(_, p)| p).collect::<Vec<_>>()
            });
            boundary.push(a);
            if ka <= kb {
                boundary.extend(split.iter().copied());
            } else {
                boundary.extend(split.iter().rev().copied());
            }
        }
        if boundary.len() == 3 {
            triangles.push(triangle);
        } else {
            let [a, b, c] = triangle.points;
            let center = a + (b - a) / 3. + (c - a) / 3.;
            for i in 0..boundary.len() {
                let points = [center, boundary[i], boundary[(i + 1) % boundary.len()]];
                if (points[1] - points[0])
                    .cross(points[2] - points[0])
                    .length_squared()
                    > 0.
                {
                    triangles.push(ClippedTriangle {
                        points,
                        source: triangle.source,
                    });
                }
            }
        }
    }
    mesh.triangles = triangles;
}

/// Retain the intersection of `normal · point <= offset_m` for every plane.
///
/// `cap=true` requires each actual slice network to be closed. Open display
/// surfaces (terrain, linework and attachments) should explicitly use false.
/// Input identities survive every cut; new faces carry the creating plane ID.
pub fn clip_mesh(
    mesh: &SurfaceMesh,
    planes: &[CuttingPlane],
    cap: bool,
) -> Result<CutawayMesh, String> {
    if mesh
        .triangles
        .iter()
        .flatten()
        .chain(mesh.edges.iter().flatten())
        .any(|p| !p.is_finite())
    {
        return Err("Cutaway source contains non-finite coordinates".into());
    }
    if mesh
        .triangles
        .iter()
        .any(|&[a, b, c]| !(b - a).cross(c - a).is_finite())
        || mesh.edges.iter().any(|&[a, b]| !(b - a).is_finite())
    {
        return Err("Cutaway source exceeds the numeric coordinate range".into());
    }
    let reference = mesh
        .triangles
        .first()
        .map(|t| t[0])
        .or_else(|| mesh.edges.first().map(|e| e[0]))
        .unwrap_or(DVec3::ZERO);
    let planes = planes
        .iter()
        .map(|p| Plane::new(p, reference))
        .collect::<Result<Vec<_>, _>>()?;
    let mut result = CutawayMesh {
        triangles: mesh
            .triangles
            .iter()
            .enumerate()
            .map(|(i, &points)| ClippedTriangle {
                points,
                source: SurfaceOrigin::Input(i),
            })
            .collect(),
        edges: mesh.edges.clone(),
        edge_sources: (0..mesh.edges.len()).map(SurfaceOrigin::Input).collect(),
    };
    let conform = cap && !planes.is_empty();
    for plane in planes {
        let has_inside = result
            .triangles
            .iter()
            .flat_map(|t| t.points)
            .any(|p| plane.distance(p) < -EPS);
        let has_outside = result
            .triangles
            .iter()
            .flat_map(|t| t.points)
            .any(|p| plane.distance(p) > EPS);
        (result.edges, result.edge_sources) = result
            .edges
            .into_iter()
            .zip(result.edge_sources)
            .filter_map(|(edge, source)| clip_segment(edge, plane).map(|edge| (edge, source)))
            .unzip();
        if !has_outside {
            continue;
        }
        if cap && !has_inside {
            // A plane tangent to the removed side leaves no volume. Keeping
            // just its old coplanar face would produce a ghost surface.
            result.triangles.clear();
            result.edges.clear();
            result.edge_sources.clear();
            continue;
        }
        result.triangles = result
            .triangles
            .into_iter()
            .flat_map(|t| {
                clip_triangle(t.points, plane)
                    .into_iter()
                    .map(move |points| ClippedTriangle {
                        points,
                        source: t.source,
                    })
            })
            .collect();
        if cap {
            weld_cut_vertices(&mut result, plane)?;
            let (faces, edges) = caps(&result.triangles, plane)?;
            result.triangles.extend(faces);
            result.edge_sources.extend(std::iter::repeat_n(
                SurfaceOrigin::Cap(plane.id),
                edges.len(),
            ));
            result.edges.extend(edges);
        }
    }
    if conform {
        conform_surface_edges(&mut result);
    }
    Ok(result)
}

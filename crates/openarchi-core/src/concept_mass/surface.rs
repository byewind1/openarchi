//! Editable planar face partitions. The optional polyhedron is the sole geometric
//! authority after an explicit face cut; reference contours remain derived.
use super::*;
use geo::{Area, BooleanOps, Coord, LineString, Polygon, TriangulateEarcut};
use glam::DVec3 as V;
use std::collections::{BTreeMap, BTreeSet};
const EPS: f64 = 1e-6;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolyFace {
    pub outer: Vec<usize>,
    #[serde(default)]
    pub holes: Vec<Vec<usize>>,
    pub partition: u64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Polyhedron {
    pub vertices: Vec<[f64; 3]>,
    pub faces: Vec<PolyFace>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarFace {
    pub outer: Vec<V>,
    pub holes: Vec<Vec<V>>,
    pub triangles: Vec<[V; 3]>,
    pub partition: u64,
}
impl PlanarFace {
    pub fn normal(&self) -> V {
        let t = self.triangles[0];
        (t[1] - t[0]).cross(t[2] - t[0]).normalize()
    }
    pub fn edges(&self) -> impl Iterator<Item = [V; 2]> + '_ {
        std::iter::once(&self.outer)
            .chain(&self.holes)
            .flat_map(|r| {
                r.iter()
                    .copied()
                    .zip(r.iter().copied().cycle().skip(1))
                    .take(r.len())
                    .map(|(a, b)| [a, b])
            })
    }
}
fn key(p: V) -> [u64; 3] {
    p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() })
}
fn edge_key(a: V, b: V) -> ([u64; 3], [u64; 3]) {
    let (a, b) = (key(a), key(b));
    if a < b { (a, b) } else { (b, a) }
}
fn basis(points: &[V]) -> Result<(V, V, V, V), String> {
    let o = *points.first().ok_or("Invalid concept mass face")?;
    let n = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .fold(V::ZERO, |n, (a, b)| n + (*a - o).cross(*b - o))
        .normalize_or_zero();
    let u = points
        .iter()
        .map(|p| *p - o)
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .unwrap_or(V::ZERO)
        .normalize_or_zero();
    let u = (u - n * u.dot(n)).normalize_or_zero();
    if n.length() < 0.9 || u.length() < 0.9 {
        return Err("Invalid concept mass face".into());
    }
    Ok((o, u, n.cross(u).normalize(), n))
}
fn polygon(outer: &[V], holes: &[Vec<V>], o: V, u: V, v: V) -> Polygon<f64> {
    let ring = |r: &[V]| {
        let mut c: Vec<_> = r
            .iter()
            .map(|p| {
                let d = *p - o;
                Coord {
                    x: d.dot(u),
                    y: d.dot(v),
                }
            })
            .collect();
        if let Some(a) = c.first().copied() {
            c.push(a)
        }
        LineString(c)
    };
    Polygon::new(ring(outer), holes.iter().map(|r| ring(r)).collect())
}
fn triangulate(outer: &[V], holes: &[Vec<V>]) -> Result<Vec<[V; 3]>, String> {
    let (o, u, v, n) = basis(outer)?;
    let poly = polygon(outer, holes, o, u, v);
    let known: Vec<_> = outer
        .iter()
        .chain(holes.iter().flatten())
        .copied()
        .collect();
    let mut t: Vec<_> = poly
        .earcut_triangles()
        .into_iter()
        .map(|t| t.to_array())
        .map(|t| {
            let mut t = t.map(|p| {
                let q = o + u * p.x + v * p.y;
                known
                    .iter()
                    .min_by(|a, b| {
                        let dist = |a: V| {
                            let d = a - o;
                            (d.dot(u) - p.x).hypot(d.dot(v) - p.y)
                        };
                        dist(**a).total_cmp(&dist(**b))
                    })
                    .copied()
                    .filter(|a| {
                        let d = *a - o;
                        (d.dot(u) - p.x).hypot(d.dot(v) - p.y) < EPS
                    })
                    .unwrap_or(q)
            });
            if (t[1] - t[0]).cross(t[2] - t[0]).dot(n) < 0. {
                t.swap(1, 2)
            }
            t
        })
        .filter(|t| {
            let longest = t[0]
                .distance(t[1])
                .max(t[1].distance(t[2]))
                .max(t[2].distance(t[0]));
            (t[1] - t[0]).cross(t[2] - t[0]).length() > EPS * longest
        })
        .collect();
    // A rotated plane projection can turn a collinear boundary station into a
    // microscopic ear. Discard its collinear 3D triangle, then restore every
    // boundary station on actual 3D edges, including stations used by other ears.
    // This preserves exact shared edges after affine height changes.
    for point in known {
        let mut refined = Vec::new();
        for tri in t {
            if tri.iter().any(|q| q.distance(point) < EPS) {
                refined.push(tri);
                continue;
            }
            let mut split = false;
            for i in 0..3 {
                let (a, b, c) = (tri[i], tri[(i + 1) % 3], tri[(i + 2) % 3]);
                let d = b - a;
                let station = (point - a).dot(d) / d.length_squared();
                if station > 0. && station < 1. && point.distance(a + d * station) < EPS {
                    refined.extend([[a, point, c], [point, b, c]]);
                    split = true;
                    break;
                }
            }
            if !split {
                refined.push(tri);
            }
        }
        t = refined;
    }
    if t.is_empty()
        || (t
            .iter()
            .map(|t| (t[1] - t[0]).cross(t[2] - t[0]).dot(n).abs() * 0.5)
            .sum::<f64>()
            - poly.unsigned_area())
        .abs()
            > EPS * poly.unsigned_area().max(1.)
    {
        return Err("Invalid concept mass face".into());
    }
    Ok(t)
}
/// Merge only edge-connected coplanar triangles with the same authored partition.
/// Cancelling internal half edges recovers one polygon (and its holes), so a
/// planar four-corner face remains one quad despite GPU triangulation.
pub fn coalesce(input: Vec<(u64, [V; 3])>) -> Result<Vec<PlanarFace>, String> {
    let mut parent: Vec<_> = (0..input.len()).collect();
    fn root(p: &mut [usize], i: usize) -> usize {
        if p[i] != i {
            p[i] = root(p, p[i])
        }
        p[i]
    }
    let mut edges: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (i, (_, t)) in input.iter().enumerate() {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            edges.entry(edge_key(a, b)).or_default().push(i);
        }
    }
    for ids in edges.values() {
        if ids.len() != 2 {
            continue;
        }
        let (a, b) = (ids[0], ids[1]);
        let (pa, ta) = input[a];
        let (pb, tb) = input[b];
        if pa != pb {
            continue;
        }
        let n = (ta[1] - ta[0]).cross(ta[2] - ta[0]).normalize();
        let m = (tb[1] - tb[0]).cross(tb[2] - tb[0]).normalize();
        if n.dot(m) > 1. - 1e-10 && tb.iter().all(|p| (*p - ta[0]).dot(n).abs() <= EPS) {
            let ra = root(&mut parent, a);
            let rb = root(&mut parent, b);
            parent[rb] = ra;
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..input.len() {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut out = vec![];
    for indices in groups.values() {
        let mut boundary: BTreeMap<_, (V, V)> = BTreeMap::new();
        for &i in indices {
            let t = input[i].1;
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let k = edge_key(a, b);
                if boundary.remove(&k).is_none() {
                    boundary.insert(k, (a, b));
                }
            }
        }
        let mut rings = vec![];
        while let Some((&k, &(a, b))) = boundary.first_key_value() {
            boundary.remove(&k);
            let mut ring = vec![a];
            let mut q = b;
            let mut guard = 0;
            while key(q) != key(a) {
                ring.push(q);
                let (&k, &(_, next)) = boundary
                    .iter()
                    .find(|(_, (p, _))| key(*p) == key(q))
                    .ok_or_else(|| "Invalid concept mass face")?;
                boundary.remove(&k);
                q = next;
                guard += 1;
                if guard > input.len() * 3 {
                    return Err("Invalid concept mass face".into());
                }
            }
            if ring.len() < 3 {
                return Err("Invalid concept mass face".into());
            }
            rings.push(ring);
        }
        let t = input[indices[0]].1;
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize();
        let area = |r: &Vec<V>| {
            r.iter()
                .zip(r.iter().cycle().skip(1))
                .take(r.len())
                .fold(V::ZERO, |s, (a, b)| s + (*a - t[0]).cross(*b - t[0]))
                .dot(n)
                .abs()
        };
        let i = (0..rings.len())
            .max_by(|a, b| area(&rings[*a]).total_cmp(&area(&rings[*b])))
            .ok_or("Invalid concept mass face")?;
        let outer = rings.remove(i);
        out.push(PlanarFace {
            outer,
            holes: rings,
            triangles: indices.iter().map(|i| input[*i].1).collect(),
            partition: input[indices[0]].0,
        });
    }
    out.sort_by(|a, b| {
        a.partition
            .cmp(&b.partition)
            .then_with(|| key(a.outer[0]).cmp(&key(b.outer[0])))
    });
    Ok(out)
}
pub fn legacy_faces(
    e: &Element,
    g: &crate::slab_geometry::DerivedSlab,
) -> Result<Vec<PlanarFace>, String> {
    coalesce(
        super::face_triangles_from_legacy(e, g)?
            .into_iter()
            .map(|(f, t)| {
                (
                    match f {
                        MassFace::Top => 0,
                        MassFace::Bottom => 1,
                        MassFace::Side(i) => 2 + i as u64,
                        MassFace::Surface(_) => unreachable!(),
                    },
                    t,
                )
            })
            .collect(),
    )
}
impl Polyhedron {
    pub fn patches(&self) -> Result<Vec<PlanarFace>, String> {
        if self.vertices.len() > 4096
            || self.faces.len() > 4096
            || self
                .vertices
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 100000.)
        {
            return Err("Invalid concept mass face".into());
        }
        let mut input = vec![];
        for f in &self.faces {
            let ring = |r: &[usize]| {
                r.iter()
                    .map(|i| {
                        self.vertices
                            .get(*i)
                            .copied()
                            .map(V::from_array)
                            .ok_or("Invalid concept mass face".to_owned())
                    })
                    .collect::<Result<Vec<_>, _>>()
            };
            for t in triangulate(
                &ring(&f.outer)?,
                &f.holes
                    .iter()
                    .map(|h| ring(h))
                    .collect::<Result<Vec<_>, _>>()?,
            )? {
                input.push((f.partition, t));
            }
        }
        coalesce(input)
    }
    pub fn canonicalize(&mut self) -> Result<(), String> {
        // A real collapse changes topology: weld coincident stations and remove
        // only genuinely linear/point faces. Non-collinear invalid faces remain
        // errors, and the final shell/volume/intersection checks still apply.
        let mut unique: Vec<V> = Vec::new();
        let mut remap = Vec::new();
        for &q in &self.vertices {
            let q = V::from_array(q);
            if !q.is_finite() {
                return Err("Invalid concept mass face".into());
            }
            let i = unique
                .iter()
                .position(|v| v.distance(q) <= EPS)
                .unwrap_or_else(|| {
                    unique.push(q);
                    unique.len() - 1
                });
            remap.push(i);
        }
        let clean = |ring: &[usize]| -> Result<Vec<usize>, String> {
            let mut out = Vec::new();
            for &i in ring {
                let i = *remap.get(i).ok_or("Invalid concept mass face")?;
                if out.last() != Some(&i) {
                    out.push(i);
                }
            }
            if out.len() > 1 && out.first() == out.last() {
                out.pop();
            }
            if out.len() < 3 {
                return Ok(vec![]);
            }
            let a = unique[out[0]];
            let d = (unique[out[1]] - a).normalize_or_zero();
            if out
                .iter()
                .all(|i| (unique[*i] - a).cross(d).length() <= EPS)
            {
                return Ok(vec![]);
            }
            Ok(out)
        };
        let mut faces = Vec::new();
        for f in &self.faces {
            let outer = clean(&f.outer)?;
            if outer.is_empty() {
                continue;
            }
            let holes = f
                .holes
                .iter()
                .map(|h| clean(h))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|h| !h.is_empty())
                .collect();
            faces.push(PolyFace {
                outer,
                holes,
                partition: f.partition,
            });
        }
        self.vertices = unique.into_iter().map(|v| v.to_array()).collect();
        self.faces = faces;
        *self = from_patches(&self.patches()?);
        Ok(())
    }
    pub fn edges(&self) -> Result<Vec<[usize; 2]>, String> {
        let mut e = BTreeSet::new();
        for f in &self.faces {
            for r in std::iter::once(&f.outer).chain(&f.holes) {
                for (&a, &b) in r.iter().zip(r.iter().cycle().skip(1)).take(r.len()) {
                    e.insert(if a < b { [a, b] } else { [b, a] });
                }
            }
        }
        Ok(e.into_iter().collect())
    }
}
pub fn from_patches(patches: &[PlanarFace]) -> Polyhedron {
    let mut vertices: Vec<[f64; 3]> = vec![];
    let mut map = BTreeMap::new();
    let mut node = |p: V| {
        *map.entry(key(p)).or_insert_with(|| {
            let i = vertices.len();
            vertices.push(p.to_array());
            i
        })
    };
    let faces = patches
        .iter()
        .map(|p| PolyFace {
            outer: p.outer.iter().map(|p| node(*p)).collect(),
            holes: p
                .holes
                .iter()
                .map(|r| r.iter().map(|p| node(*p)).collect())
                .collect(),
            partition: p.partition,
        })
        .collect();
    Polyhedron { vertices, faces }
}
pub fn promote(e: &Element) -> Result<Polyhedron, String> {
    let Shape::ConceptMass { spec } = &e.shape else {
        return Err("Element is not a concept mass".into());
    };
    if let Some(p) = &spec.polyhedron {
        return Ok(p.clone());
    }
    if spec
        .arcs
        .iter()
        .chain(spec.hole_arcs.iter().flatten())
        .any(Option::is_some)
    {
        return Err("Face cutting currently requires straight mass boundaries".into());
    }
    let g = super::derive(e, 0.).map_err(|e| e.message)?;
    Ok(from_patches(
        g.mass_faces.as_ref().ok_or("Invalid concept mass face")?,
    ))
}
pub fn derive_into(
    spec: &ConceptMassSpec,
    base: f64,
    g: &mut crate::slab_geometry::DerivedSlab,
) -> Result<(), String> {
    let p = spec
        .polyhedron
        .as_ref()
        .ok_or("Invalid concept mass face")?;
    let mut faces = p.patches()?;
    for f in &mut faces {
        for q in f
            .outer
            .iter_mut()
            .chain(f.holes.iter_mut().flatten())
            .chain(f.triangles.iter_mut().flatten())
        {
            q.z += base;
        }
    }
    g.polyhedral = true;
    g.caps = faces.iter().flat_map(|f| f.triangles.clone()).collect();
    g.sides.clear();
    let mut edges = BTreeMap::new();
    for f in &faces {
        for [a, b] in f.edges() {
            edges.entry(edge_key(a, b)).or_insert([a, b]);
        }
    }
    g.edges = edges.into_values().collect();
    g.mass_faces = Some(faces);
    super::deformation::finish_geometry(spec, base, g, false)
}
/// Open-surface branch for explicitly marked imported sheets
/// (`ConceptMassSpec::imported_open_surface`). Reuses the same `patches()`
/// coplanar triangulation, edges and `mass_faces` as `derive_into`, but makes
/// no closed-shell, positive-volume or self-intersection claim: volume is 0,
/// `volume_source` is `OpenSurface`. The native closed-shell contract in
/// `deformation::finish_geometry` is untouched.
pub fn derive_open_into(
    spec: &ConceptMassSpec,
    base: f64,
    g: &mut crate::slab_geometry::DerivedSlab,
) -> Result<(), String> {
    use crate::derived_geometry::VolumeSource;
    let p = spec
        .polyhedron
        .as_ref()
        .ok_or("Invalid concept mass face")?;
    let mut faces = p.patches()?;
    for f in &mut faces {
        for q in f
            .outer
            .iter_mut()
            .chain(f.holes.iter_mut().flatten())
            .chain(f.triangles.iter_mut().flatten())
        {
            q.z += base;
        }
    }
    g.polyhedral = true;
    g.caps = faces.iter().flat_map(|f| f.triangles.clone()).collect();
    g.sides.clear();
    let mut edges = BTreeMap::new();
    for f in &faces {
        for [a, b] in f.edges() {
            edges.entry(edge_key(a, b)).or_insert([a, b]);
        }
    }
    g.edges = edges.into_values().collect();
    let mut lo = V::splat(f64::INFINITY);
    let mut hi = V::splat(f64::NEG_INFINITY);
    for triangle in &g.caps {
        for q in triangle {
            if !q.is_finite() || q.abs().max_element() >= 100000. {
                return Err("Invalid concept mass deformation".into());
            }
            lo = lo.min(*q);
            hi = hi.max(*q);
        }
    }
    if g.caps.is_empty() || !(lo.is_finite() && hi.is_finite()) {
        return Err("Invalid concept mass deformation".into());
    }
    g.authored_vertices = Some(
        p.vertices
            .iter()
            .map(|q| V::from_array(*q) + V::Z * base)
            .collect(),
    );
    g.bounds = [lo, hi];
    g.volume_m3 = 0.;
    g.sampled_volume_m3 = 0.;
    g.volume_source = VolumeSource::OpenSurface;
    // Display-only plan projection: the union of the displayed triangles. A
    // sheet has no authoritative footprint and is excluded from GFA.
    use geo::{Area, BooleanOps, Coord, LineString, MultiPolygon, Polygon};
    let mut projection = MultiPolygon::new(vec![]);
    for t in &g.caps {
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
    g.plan_area_m2 = projection.unsigned_area();
    g.plan_paths = projection
        .0
        .iter()
        .flat_map(|poly| std::iter::once(poly.exterior()).chain(poly.interiors()))
        .map(|ring| {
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
    g.mass_faces = Some(faces);
    Ok(())
}

fn finish(source: &Element, mut p: Polyhedron) -> Result<Element, String> {
    p.canonicalize()?;
    let Shape::ConceptMass { spec } = &source.shape else {
        unreachable!()
    };
    let mut s = spec.clone();
    s.polyhedron = Some(p);
    s.deformation.clear();
    s.arcs.clear();
    s.hole_arcs.clear();
    let pts = &s.polyhedron.as_ref().unwrap().vertices;
    s.bottom_offset = pts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    s.height = pts.iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max) - s.bottom_offset;
    // The original contour remains a legacy reference, just as it does for
    // displaced cages. The polyhedron alone owns geometry. Its XY projection
    // may legitimately contain sub-centimetre corners, so never feed that
    // derived display boundary back through the slab-creation minimums.
    let mut e = source.clone();
    s.validate()?;
    e.shape = Shape::ConceptMass { spec: s };
    Ok(e)
}
pub fn split_face(source: &Element, index: usize, line: [V; 2]) -> Result<Element, String> {
    let mut p = promote(source)?;
    p.canonicalize()?;
    let patches = p.patches()?;
    let face = patches.get(index).ok_or("Invalid concept mass face")?;
    let (o, u, v, n) = basis(&face.outer)?;
    if line
        .iter()
        .any(|q| !q.is_finite() || (*q - o).dot(n).abs() > EPS * 10.)
    {
        return Err("Cut points must be on the same planar face".into());
    }
    let project = |q: V| {
        let d = q - o;
        glam::DVec2::new(d.dot(u), d.dot(v))
    };
    let a = project(line[0]);
    let d = (project(line[1]) - a).normalize_or_zero();
    if d.length() < 0.9 {
        return Err("Cut needs two distinct points".into());
    }
    let perpendicular = glam::DVec2::new(-d.y, d.x);
    // The Boolean engine supplies connectivity, not authoritative stations.
    // Resolve its approximate output to original vertices or analytically exact
    // line/edge crossings. A bounded 32µm resolution budget never relaxes the
    // final 1µm geometry/closed-shell checks or moves the original boundary.
    let mut exact: Vec<V> = face
        .outer
        .iter()
        .chain(face.holes.iter().flatten())
        .copied()
        .collect();
    for [x, y] in face.edges() {
        let sx = (project(x) - a).dot(perpendicular);
        let sy = (project(y) - a).dot(perpendicular);
        if sx * sy < 0. {
            let q = x + (y - x) * (sx / (sx - sy));
            if !exact.iter().any(|p| p.distance(q) <= EPS) {
                exact.push(q);
            }
        }
    }
    let poly = polygon(&face.outer, &face.holes, o, u, v);
    let extent = face
        .outer
        .iter()
        .map(|p| (*p - o).length())
        .fold(1., f64::max)
        * 16.
        + (line[0] - o).length() * 2.;
    let mut replacement = vec![];
    for sign in [-1., 1.] {
        let c = a + perpendicular * extent * sign;
        let ring = vec![
            a - d * extent,
            a + d * extent,
            c + d * extent,
            c - d * extent,
            a - d * extent,
        ];
        let half = Polygon::new(
            LineString(ring.into_iter().map(|p| Coord { x: p.x, y: p.y }).collect()),
            vec![],
        );
        let result = poly.intersection(&half);
        if result.unsigned_area() < EPS
            || (result.unsigned_area() - poly.unsigned_area()).abs() < EPS
        {
            return Err("Cut must cross the face interior".into());
        }
        let partition = p
            .faces
            .iter()
            .map(|f| f.partition)
            .max()
            .unwrap_or(0)
            .checked_add(1 + u64::from(sign > 0.))
            .ok_or("Too many face partitions")?;
        for polygon in result.0 {
            if polygon.unsigned_area() <= EPS * EPS {
                continue;
            }
            let positive = polygon.signed_area() > 0.;
            let convert = |r: &LineString<f64>| {
                r.0[..r.0.len() - 1]
                    .iter()
                    .map(|p| {
                        exact
                            .iter()
                            .map(|q| {
                                let local = project(*q);
                                ((local.x - p.x).hypot(local.y - p.y), *q)
                            })
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .filter(|(distance, _)| *distance <= 32. * EPS)
                            .map(|(_, q)| q)
                            .ok_or_else(|| {
                                "Cannot resolve cut intersections; snap to an existing node or edge"
                                    .to_owned()
                            })
                    })
                    .collect::<Result<Vec<_>, String>>()
            };
            let mut outer = convert(polygon.exterior())?;
            if !positive {
                outer.reverse();
            }
            let holes: Vec<Vec<V>> = polygon
                .interiors()
                .iter()
                .map(convert)
                .collect::<Result<_, _>>()?;
            // Resolve shared stations before triangulating; raw Boolean output
            // may contain near-duplicate boundary coordinates at large origins.
            let triangles = Vec::new();
            replacement.push(PlanarFace {
                outer,
                holes,
                triangles,
                partition,
            });
        }
    }
    let mut all = patches;
    all.remove(index);
    all.extend(replacement);
    // Snap intersections onto original boundary edges, then propagate every new
    // boundary vertex into neighbouring rings to avoid cracks and T junctions.
    let old: Vec<_> = p.vertices.iter().copied().map(V::from_array).collect();
    let segments: Vec<_> = p.edges()?.iter().map(|[a, b]| [old[*a], old[*b]]).collect();
    for face in &mut all {
        for q in face.outer.iter_mut().chain(face.holes.iter_mut().flatten()) {
            if let Some(&v) = old.iter().find(|v| v.distance(*q) < EPS) {
                *q = v;
                continue;
            }
            if let Some((_, v)) = segments
                .iter()
                .filter_map(|[a, b]| {
                    let d = *b - *a;
                    let t = (*q - *a).dot(d) / d.length_squared();
                    let v = *a + d * t;
                    ((-EPS..=1. + EPS).contains(&t) && v.distance(*q) < EPS)
                        .then_some((v.distance(*q), v))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
            {
                *q = v;
            }
        }
    }
    let mut canonical = old.clone();
    for f in &mut all {
        for q in f.outer.iter_mut().chain(f.holes.iter_mut().flatten()) {
            if let Some(v) = canonical.iter().find(|v| v.distance(*q) < EPS) {
                *q = *v;
            } else {
                canonical.push(*q);
            }
        }
    }
    let nodes: Vec<_> = all
        .iter()
        .flat_map(|f| f.outer.iter().chain(f.holes.iter().flatten()))
        .copied()
        .collect();
    for face in &mut all {
        for r in std::iter::once(&mut face.outer).chain(&mut face.holes) {
            let original = r.clone();
            r.clear();
            for (&a, &b) in original
                .iter()
                .zip(original.iter().cycle().skip(1))
                .take(original.len())
            {
                r.push(a);
                let d = b - a;
                let len = d.length_squared();
                let mut middle: Vec<_> = nodes
                    .iter()
                    .filter_map(|q| {
                        let t = (*q - a).dot(d) / len;
                        ((EPS..1. - EPS).contains(&t) && q.distance(a + d * t) < EPS)
                            .then_some((t, *q))
                    })
                    .collect();
                middle.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (_, q) in middle {
                    if r.last().is_none_or(|p| p.distance(q) > EPS) {
                        r.push(q)
                    }
                }
            }
        }
    }
    finish(source, from_patches(&all))
}
/// Upgrade a legacy cage only when an edit actually lands on another station.
/// Ordinary edits keep their existing parameter representation and file version.
pub fn collapsed_legacy_points(
    source: &Element,
    moving: &[V],
    delta: V,
) -> Result<Option<Element>, String> {
    let Shape::ConceptMass { spec } = &source.shape else {
        return Err("Element is not a concept mass".into());
    };
    let old: Vec<V> = deformation::control_points(spec, 0.)
        .into_iter()
        .flatten()
        .collect();
    let collision = moving.iter().any(|a| {
        old.iter().any(|b| {
            !moving.iter().any(|p| p.distance(*b) <= EPS) && (*a + delta).distance(*b) <= EPS
        })
    });
    if !collision {
        return Ok(None);
    }
    let mut p = promote(source)?;
    for q in &mut p.vertices {
        let v = V::from_array(*q);
        if moving.iter().any(|a| a.distance(v) <= EPS) {
            *q = (v + delta).to_array();
        }
    }
    finish(source, p).map(Some)
}
pub fn move_edge(source: &Element, index: usize, delta: V) -> Result<Element, String> {
    let mut p = promote(source)?;
    let edge = *p.edges()?.get(index).ok_or("Invalid concept mass edge")?;
    for i in edge {
        p.vertices[i] = (V::from_array(p.vertices[i]) + delta).to_array();
    }
    finish(source, p)
}
pub fn move_vertex(source: &Element, index: usize, delta: V) -> Result<Element, String> {
    let mut p = promote(source)?;
    let q = p
        .vertices
        .get_mut(index)
        .ok_or("Invalid concept mass edge")?;
    *q = (V::from_array(*q) + delta).to_array();
    finish(source, p)
}
pub fn insert_vertex(source: &Element, index: usize, point: V) -> Result<Element, String> {
    let mut p = promote(source)?;
    let [a, b] = *p.edges()?.get(index).ok_or("Invalid concept mass edge")?;
    let (x, y) = (V::from_array(p.vertices[a]), V::from_array(p.vertices[b]));
    let d = y - x;
    let t = (point - x).dot(d) / d.length_squared();
    if !(1e-6..1. - 1e-6).contains(&t) {
        return Err("Invalid concept mass edge".into());
    }
    let i = p.vertices.len();
    p.vertices.push((x + d * t).to_array());
    for f in &mut p.faces {
        for r in std::iter::once(&mut f.outer).chain(&mut f.holes) {
            let mut n = vec![];
            for j in 0..r.len() {
                let (u, v) = (r[j], r[(j + 1) % r.len()]);
                n.push(u);
                if (u == a && v == b) || (u == b && v == a) {
                    n.push(i);
                }
            }
            *r = n;
        }
    }
    finish(source, p)
}
pub fn face_for_legacy_edge(source: &Element, index: usize) -> Result<usize, String> {
    let p = promote(source)?;
    let [a, b] = *p.edges()?.get(index).ok_or("Invalid concept mass edge")?;
    let a = V::from_array(p.vertices[a]);
    let b = V::from_array(p.vertices[b]);
    p.patches()?
        .iter()
        .enumerate()
        .filter(|(_, f)| f.edges().any(|[x, y]| edge_key(x, y) == edge_key(a, b)))
        .min_by(|(_, a), (_, b)| a.normal().z.abs().total_cmp(&b.normal().z.abs()))
        .map(|(i, _)| i)
        .ok_or("Invalid concept mass face".into())
}
pub fn push_face(source: &Element, index: usize, distance: f64) -> Result<Element, String> {
    let mut p = promote(source)?;
    p.canonicalize()?;
    let faces = p.patches()?;
    let face = faces.get(index).ok_or("Invalid concept mass face")?;
    let n = face.normal();
    let keys: BTreeSet<_> = face
        .outer
        .iter()
        .chain(face.holes.iter().flatten())
        .map(|p| key(*p))
        .collect();
    for q in &mut p.vertices {
        let v = V::from_array(*q);
        if keys.contains(&key(v)) {
            *q = (v + n * distance).to_array();
        }
    }
    finish(source, p)
}
pub fn set_envelope(spec: &mut ConceptMassSpec, height: f64, bottom: f64) -> Result<(), String> {
    let old = spec.envelope_bottom();
    let scale = height / spec.envelope_height();
    if let Some(p) = &mut spec.polyhedron {
        for v in &mut p.vertices {
            v[2] = bottom + (v[2] - old) * scale;
        }
    }
    spec.height = height;
    spec.bottom_offset = bottom;
    spec.validate()
}

/// The offset stays in the chosen face plane, perpendicular to the copied edge.
pub fn copied_edge_line(
    source: &Element,
    face: usize,
    edge: MassEdge,
    distance: f64,
) -> Result<[V; 2], String> {
    if !distance.is_finite() {
        return Err("Invalid edit parameters".into());
    }
    let Shape::ConceptMass { spec } = &source.shape else {
        return Err("Element is not a concept mass".into());
    };
    let segments: Vec<_> = deformation::edge_segments(spec, 0.)
        .into_iter()
        .filter(|(e, _)| *e == edge)
        .collect();
    if segments.len() != 1 {
        return Err("Select a straight boundary edge".into());
    }
    let [a, b] = segments[0].1;
    let g = super::derive(source, 0.).map_err(|e| e.message)?;
    let f = g
        .mass_faces
        .as_ref()
        .and_then(|f| f.get(face))
        .ok_or("Invalid concept mass face")?;
    if !f.edges().any(|[x, y]| {
        (x.distance(a) < EPS && y.distance(b) < EPS) || (x.distance(b) < EPS && y.distance(a) < EPS)
    }) {
        return Err("Select a face adjoining the copied edge".into());
    }
    let offset = f.normal().cross((b - a).normalize()) * distance;
    Ok([a + offset, b + offset])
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
    fn surface_cut_closed_quads_history_and_storage() {
        use crate::model::ModelAdapter;
        let source = fixture();
        let cut = split_face(&source, 0, [V::new(3., 1., 6.), V::new(3., 5., 6.)]).unwrap();
        let g = super::super::derive(&cut, 0.).unwrap();
        assert!((g.volume_m3 - 288.).abs() < 1e-6);
        let f = g.mass_faces.as_ref().unwrap();
        assert_eq!(f.len(), 7);
        assert_eq!(f.iter().filter(|f| f.normal().z > 0.9).count(), 2);
        assert!(
            f.iter()
                .filter(|f| f.normal().z > 0.9)
                .all(|f| f.outer.len() == 4)
        );
        let mut p = crate::model::Project::default();
        p.add(source.story, source.material, source.shape.clone());
        p.elements[0] = source.clone();
        let mut editor = crate::editor::Editor::new(p);
        editor
            .reshape(crate::reshape::ReshapeCommand::MassSurfaceCut {
                id: source.id,
                face: 0,
                line: [V::new(3., 1., 6.), V::new(3., 5., 6.)],
            })
            .unwrap();
        let bytes = crate::storage::JsonAdapter.export(&editor.project).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["schema_version"],
            43
        );
        assert_eq!(
            crate::storage::JsonAdapter.import(&bytes).unwrap(),
            editor.project
        );
        editor.undo();
        assert_eq!(editor.project.elements[0], source);
        editor.redo();
        assert_eq!(editor.project.elements[0], cut);
        let mut raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        raw["schema_version"] = 42.into();
        assert!(
            crate::storage::JsonAdapter
                .import(&serde_json::to_vec(&raw).unwrap())
                .is_err()
        );
        let i = f.iter().position(|f| f.normal().z > 0.9).unwrap();
        let pushed = push_face(&cut, i, 0.4).unwrap();
        assert!(super::super::derive(&pushed, 0.).unwrap().volume_m3 > 288.);
    }
    #[test]
    fn surface_sloped_coplanar_quad_large_coordinates_and_copy_cut() {
        let mut e = fixture();
        if let Shape::ConceptMass { spec } = &mut e.shape {
            for p in &mut spec.outline {
                p.x += 64000.;
                p.y += 72000.;
            }
        }
        e = deformation::moved_edge(
            &e,
            MassEdge {
                index: 0,
                kind: EdgeKind::Upper,
            },
            V::new(0., -0.5, -5.9),
        )
        .unwrap();
        let g = super::super::derive(&e, 0.).unwrap();
        assert_eq!(g.mass_faces.as_ref().unwrap()[0].outer.len(), 4);
        let line = copied_edge_line(
            &e,
            0,
            MassEdge {
                index: 0,
                kind: EdgeKind::Upper,
            },
            2.,
        )
        .unwrap();
        let cut = split_face(&e, 0, line).unwrap();
        assert!((super::super::derive(&cut, 0.).unwrap().volume_m3 - g.volume_m3).abs() < 1e-5);
        assert_eq!(
            super::super::derive(&cut, 0.)
                .unwrap()
                .mass_faces
                .unwrap()
                .len(),
            7
        );
        assert!(split_face(&e, 0, [line[0], line[0]]).is_err());
        assert!(split_face(&e, 0, [line[0] + V::Z, line[1]]).is_err());
    }
    #[test]
    fn surface_cut_hole_concavity_repeated_cut_and_continuing_edits() {
        let mut source = fixture();
        if let Shape::ConceptMass { spec } = &mut source.shape {
            spec.holes = vec![vec![
                Point::new(3., 2.),
                Point::new(3., 4.),
                Point::new(5., 4.),
                Point::new(5., 2.),
            ]];
        }
        let cut = split_face(&source, 0, [V::new(4., 0., 6.), V::new(4., 6., 6.)]).unwrap();
        let g = super::super::derive(&cut, 0.).unwrap();
        assert!((g.volume_m3 - 264.).abs() < 1e-6);
        let faces = g.mass_faces.unwrap();
        assert_eq!(faces.iter().filter(|f| f.normal().z > 0.9).count(), 2);
        let i = faces
            .iter()
            .position(|f| f.normal().z > 0.9 && f.outer.iter().any(|p| p.x == 0.))
            .unwrap();
        let twice = split_face(&cut, i, [V::new(0., 3., 6.), V::new(3., 3., 6.)]).unwrap();
        let g = super::super::derive(&twice, 0.).unwrap();
        assert!((g.volume_m3 - 264.).abs() < 1e-6);
        assert_eq!(
            g.mass_faces
                .unwrap()
                .iter()
                .filter(|f| f.normal().z > 0.9)
                .count(),
            3
        );
        let mut regular =
            split_face(&fixture(), 0, [V::new(3., 1., 6.), V::new(3., 5., 6.)]).unwrap();
        let Shape::ConceptMass { spec } = &regular.shape else {
            unreachable!()
        };
        let index = spec
            .polyhedron
            .as_ref()
            .unwrap()
            .vertices
            .iter()
            .position(|p| *p == [0., 0., 6.])
            .unwrap();
        regular = move_vertex(&regular, index, V::Z * 0.5).unwrap();
        let Shape::ConceptMass { spec } = &regular.shape else {
            unreachable!()
        };
        let index = spec
            .polyhedron
            .as_ref()
            .unwrap()
            .vertices
            .iter()
            .position(|p| *p == [0., 0., 6.5])
            .unwrap();
        regular = move_vertex(&regular, index, -V::Z * 0.5).unwrap();
        assert_eq!(
            super::super::derive(&regular, 0.)
                .unwrap()
                .mass_faces
                .unwrap()
                .len(),
            7
        );
        let Shape::ConceptMass { spec } = &mut regular.shape else {
            unreachable!()
        };
        spec.set_envelope(12., 2.).unwrap();
        let g = super::super::derive(&regular, 0.).unwrap();
        assert!((g.volume_m3 - 576.).abs() < 1e-6);
        assert_eq!(g.bounds[0].z, 2.);
    }
    #[test]
    fn surface_new_seam_moves_and_inserts_without_changing_the_shell() {
        let source = split_face(&fixture(), 0, [V::new(3., 1., 6.), V::new(3., 5., 6.)]).unwrap();
        let p = promote(&source).unwrap();
        let edge = p
            .edges()
            .unwrap()
            .iter()
            .position(|[a, b]| {
                let (a, b) = (p.vertices[*a], p.vertices[*b]);
                (a[0] - 3.).abs() < EPS && (b[0] - 3.).abs() < EPS && a[2] == 6. && b[2] == 6.
            })
            .unwrap();
        let moved = move_edge(&source, edge, V::X * 0.5).unwrap();
        let g = super::super::derive(&moved, 0.).unwrap();
        assert!((g.volume_m3 - 288.).abs() < 1e-6);
        assert_eq!(g.mass_faces.unwrap().len(), 7);
        let p = promote(&moved).unwrap();
        let edge = p
            .edges()
            .unwrap()
            .iter()
            .position(|[a, b]| {
                let (a, b) = (p.vertices[*a], p.vertices[*b]);
                (a[0] - 3.5).abs() < EPS && (b[0] - 3.5).abs() < EPS && a[2] == 6. && b[2] == 6.
            })
            .unwrap();
        let inserted = insert_vertex(&moved, edge, V::new(3.5, 3., 6.)).unwrap();
        let p = promote(&inserted).unwrap();
        let i = p
            .vertices
            .iter()
            .position(|v| V::from_array(*v).distance(V::new(3.5, 3., 6.)) < EPS)
            .unwrap();
        let edited = move_vertex(&inserted, i, V::Z * 0.5).unwrap();
        assert!(super::super::derive(&edited, 0.).unwrap().volume_m3 > 288.);
    }
    #[test]
    fn surface_shared_elevation_transfer_and_plan_nodes_use_actual_geometry() {
        let source = split_face(&fixture(), 0, [V::new(3., 1., 6.), V::new(3., 5., 6.)]).unwrap();
        let mut p = crate::model::Project::default();
        p.add(0, source.material, source.shape.clone());
        let mut editor = crate::editor::Editor::new(p);
        editor.set_selection(vec![source.id]);
        editor
            .edit(crate::editing::EditCommand::Elevate(2.))
            .unwrap();
        let e = &editor.project.elements[0];
        let g = super::super::derive(e, 0.).unwrap();
        assert_eq!(g.bounds[0].z, 2.);
        assert_eq!(g.bounds[1].z, 8.);
        assert!((g.volume_m3 - 288.).abs() < 1e-6);
        editor.undo();
        assert_eq!(editor.project.elements[0], source);
        editor.redo();
        let mut target = source.clone();
        let mut taller = fixture();
        if let Shape::ConceptMass { spec } = &mut taller.shape {
            spec.height = 12.;
            spec.bottom_offset = 3.;
        }
        crate::transfer::apply_transfer(&taller, &mut target, &Default::default()).unwrap();
        let g = super::super::derive(&target, 0.).unwrap();
        assert_eq!(g.bounds[0].z, 3.);
        assert_eq!(g.bounds[1].z, 15.);
        assert_eq!(g.mass_faces.unwrap().len(), 7);
        let Shape::ConceptMass { spec } = &mut target.shape else {
            unreachable!()
        };
        let nodes = spec.plan_edit_nodes();
        assert!(nodes.iter().any(|p| (p.x - 3.).abs() < EPS));
        assert!(
            spec.plan_edit_segments()
                .iter()
                .any(|(a, b)| (a.x - 3.).abs() < EPS && (b.x - 3.).abs() < EPS)
        );
        spec.height = 20.;
        assert!(
            spec.validate().is_err(),
            "stale reference parameters must not silently override topology"
        );
    }
    #[test]
    fn surface_cube_edges_collapse_to_a_closed_triangular_prism_and_continue() {
        use crate::model::ModelAdapter;
        let source = fixture();
        for (kind, delta) in [
            (EdgeKind::Upper, -V::Z * 6.),
            (EdgeKind::Lower, V::Z * 6.),
            (EdgeKind::Upper, V::Y * 6.),
            (EdgeKind::Vertical, V::X * 8.),
        ] {
            let wedge =
                deformation::moved_edge(&source, MassEdge { index: 0, kind }, delta).unwrap();
            let p = promote(&wedge).unwrap();
            assert_eq!(p.vertices.len(), 6);
            assert_eq!(p.faces.len(), 5);
            assert_eq!(p.edges().unwrap().len(), 9);
            let g = super::super::derive(&wedge, 0.).unwrap();
            assert!((g.volume_m3 - 144.).abs() < 1e-6);
            let faces = g.mass_faces.unwrap();
            assert_eq!(faces.iter().filter(|f| f.outer.len() == 3).count(), 2);
            assert_eq!(faces.iter().filter(|f| f.outer.len() == 4).count(), 3);
            let mut project = crate::model::Project::default();
            project.add(0, wedge.material, wedge.shape.clone());
            let bytes = crate::storage::JsonAdapter.export(&project).unwrap();
            assert_eq!(crate::storage::JsonAdapter.import(&bytes).unwrap(), project);
        }
        let wedge = deformation::moved_edge(
            &source,
            MassEdge {
                index: 0,
                kind: EdgeKind::Upper,
            },
            -V::Z * 6.,
        )
        .unwrap();
        let p = promote(&wedge).unwrap();
        let edge = p
            .edges()
            .unwrap()
            .iter()
            .position(|[a, b]| p.vertices[*a][2] == 6. && p.vertices[*b][2] == 6.)
            .unwrap();
        let raised = move_edge(&wedge, edge, V::Z).unwrap();
        assert!((super::super::derive(&raised, 0.).unwrap().volume_m3 - 168.).abs() < 1e-6);
        assert!(
            move_edge(&wedge, edge, -V::Z * 6.).is_err(),
            "zero-volume collapse is rejected"
        );
        let mut project = crate::model::Project::default();
        project.add(0, source.material, source.shape.clone());
        let mut editor = crate::editor::Editor::new(project);
        editor
            .reshape(crate::reshape::ReshapeCommand::MassEdgeMove {
                id: source.id,
                edge: MassEdge {
                    index: 0,
                    kind: EdgeKind::Upper,
                },
                delta: -V::Z * 6.,
            })
            .unwrap();
        editor.undo();
        assert_eq!(editor.project.elements[0], source);
        editor.redo();
        assert_eq!(editor.project.elements[0], wedge);
    }
    #[test]
    fn surface_clipping_uses_real_cut_and_collapsed_mesh_not_old_prism_corners() {
        let source = fixture();
        let cut = split_face(&source, 0, [V::new(3., 1., 6.), V::new(3., 5., 6.)]).unwrap();
        let wedge = deformation::moved_edge(
            &source,
            MassEdge {
                index: 0,
                kind: EdgeKind::Upper,
            },
            -V::Z * 6.,
        )
        .unwrap();
        let clip = [
            Point::new(-1., -1.),
            Point::new(4., -1.),
            Point::new(4., 7.),
            Point::new(-1., 7.),
        ];
        for (e, volume) in [(cut, 144.), (wedge, 72.)] {
            let g = super::super::derive(&e, 0.).unwrap();
            let c = g.clipped(&clip, None).unwrap();
            assert!((c.metrics.unwrap().signed_volume_m3 - volume).abs() < 1e-6);
        }
        let mut hole = fixture();
        if let Shape::ConceptMass { spec } = &mut hole.shape {
            spec.holes = vec![vec![
                Point::new(3., 2.),
                Point::new(3., 4.),
                Point::new(5., 4.),
                Point::new(5., 2.),
            ]];
        }
        let cut = split_face(&hole, 0, [V::new(4., 0., 6.), V::new(4., 6., 6.)]).unwrap();
        assert_eq!(
            super::super::derive(&cut, 0.)
                .unwrap()
                .clipped(&clip, None)
                .unwrap_err()
                .code,
            "POLYHEDRAL_CLIP_UNSUPPORTED"
        );
    }
    #[test]
    fn surface_metadata_does_not_replace_analytic_curved_side_picking() {
        let mut source = fixture();
        if let Shape::ConceptMass { spec } = &mut source.shape {
            spec.arcs = vec![
                Some(ArcSegment {
                    radius: 5.,
                    clockwise: true,
                    large_arc: false,
                }),
                None,
                None,
                None,
            ];
        }
        let faces = super::super::face_triangles(&source, 0.).unwrap();
        assert!(faces.iter().any(|(f, _)| *f == MassFace::Side(0)));
        assert!(
            faces
                .iter()
                .all(|(f, _)| !matches!(f, MassFace::Surface(_)))
        );
        let p = super::super::pushed_face(&source, MassFace::Side(0), V::new(4., -2., 3.), 0.1)
            .unwrap();
        super::super::derive(&p, 0.).unwrap();
    }
    #[test]
    #[ignore = "requires an explicit protected project input and target id"]
    fn surface_current_project_copy_cut_probe() {
        use crate::model::ModelAdapter;
        let input = std::env::var("OPENARCHI_SURFACE_TEST_INPUT").unwrap();
        let id: u64 = std::env::var("OPENARCHI_SURFACE_TEST_ID")
            .unwrap()
            .parse()
            .unwrap();
        let mut project = crate::storage::JsonAdapter
            .import(&std::fs::read(input).unwrap())
            .unwrap();
        let source = project
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .clone();
        let before = super::super::derive(&source, 0.).unwrap();
        let line = copied_edge_line(
            &source,
            0,
            MassEdge {
                index: 2,
                kind: EdgeKind::Upper,
            },
            2.,
        )
        .unwrap();
        let cut = split_face(&source, 0, line).unwrap();
        let after = super::super::derive(&cut, 0.).unwrap();
        let f = &before.mass_faces.as_ref().unwrap()[0];
        let drawn = split_face(
            &source,
            0,
            [
                (f.outer[0] + f.outer[1]) * 0.5,
                (f.outer[2] + f.outer[3]) * 0.5,
            ],
        )
        .unwrap();
        super::super::derive(&drawn, 0.).unwrap();
        for (i, f) in after.mass_faces.as_ref().unwrap().iter().enumerate() {
            if f.partition >= 6 && f.normal().z > 0.5 {
                let pushed = push_face(&cut, i, 0.1)
                    .unwrap_or_else(|error| panic!("push patch {i}/{}: {error}", f.partition));
                super::super::derive(&pushed, 0.).unwrap();
            }
        }
        assert!((after.volume_m3 - before.volume_m3).abs() < 1e-5);
        assert_eq!(after.mass_faces.unwrap().len(), 7);
        *project.elements.iter_mut().find(|e| e.id == id).unwrap() = cut;
        project.validate().unwrap();
        let bytes = crate::storage::JsonAdapter.export(&project).unwrap();
        assert_eq!(crate::storage::JsonAdapter.import(&bytes).unwrap(), project);
        if let Ok(output) = std::env::var("OPENARCHI_SURFACE_TEST_OUTPUT") {
            let p = std::path::Path::new(&output);
            assert!(!p.exists());
            std::fs::write(p, crate::storage::JsonAdapter.export(&project).unwrap()).unwrap();
        }
    }
    #[test]
    fn surface_tapered_large_sloped_face_resolves_exact_boundary_stations() {
        let mut source = fixture();
        if let Shape::ConceptMass { spec } = &mut source.shape {
            spec.outline = vec![
                Point::new(64000., 72000.),
                Point::new(64009.24, 72000.),
                Point::new(64009.24, 72043.71),
                Point::new(63999.995679, 72043.71),
            ];
            spec.height = 8.23;
            spec.deformation = vec![VertexOffsets::default(); 4];
            for i in [0, 1] {
                spec.deformation[i].lower[1] = -0.4321;
                spec.deformation[i].upper = [0., -0.4321, -8.23 + 0.012345];
            }
        }
        let before = super::super::derive(&source, 0.).unwrap();
        for distance in [2., 29.828] {
            let line = copied_edge_line(
                &source,
                0,
                MassEdge {
                    index: 2,
                    kind: EdgeKind::Upper,
                },
                distance,
            )
            .unwrap();
            let cut = split_face(&source, 0, line).unwrap();
            let g = super::super::derive(&cut, 0.).unwrap();
            for (i, face) in g.mass_faces.as_ref().unwrap().iter().enumerate() {
                if face.partition >= 6 && face.normal().z > 0.5 {
                    let pushed = push_face(&cut, i, 0.1).unwrap();
                    let pushed_geometry = super::super::derive(&pushed, 0.).unwrap();
                    for ring in &pushed_geometry.plan_paths {
                        assert!(
                            (0..ring.len())
                                .all(|j| { ring[j].distance(ring[(j + 1) % ring.len()]) >= EPS })
                        );
                    }
                }
            }
            assert_eq!(g.mass_faces.unwrap().len(), 7);
            assert!((g.volume_m3 - before.volume_m3).abs() < 1e-5);
        }
    }
}

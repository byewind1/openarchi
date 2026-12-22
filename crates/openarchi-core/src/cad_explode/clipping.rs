//! Pure source-coordinate clipping for explode preparation. The CAD frame owns
//! analytic containment/intersections; this adapter only assembles editable
//! drafting results. Display tessellation is never persisted as clipped geometry.
use crate::{
    cad_frame::{CadFrame, CadFrameGeometry, ClippedEdge},
    drafting::{DraftingGeometry, DraftingSpec},
    model::Point,
    polyline_geometry::CurveSegment,
};
use geo::{Area, BooleanOps, Intersects, Validation};
use std::collections::HashMap;

pub(super) struct ClipResult {
    pub specs: Vec<DraftingSpec>,
    pub changed: bool,
}
fn clipped_edges(
    geometry: &CadFrameGeometry,
    start: Point,
    end: Point,
    arc: Option<crate::model::ArcSegment>,
) -> Result<Vec<ClippedEdge>, String> {
    // CAD can contain legitimate zero-length straight records; the common
    // frame point test handles them without inventing a line direction.
    if start == end && arc.is_none() {
        return Ok(if geometry.contains(start, 0.) {
            vec![ClippedEdge {
                start,
                end,
                arc: None,
            }]
        } else {
            Vec::new()
        });
    }
    geometry.clip_edge(start, end, arc)
}
fn whole_edge(geometry: &CadFrameGeometry, a: Point, b: Point) -> Result<bool, String> {
    let edges = clipped_edges(geometry, a, b, None)?;
    // Match the analytic frame's source-coordinate floating-point accuracy.
    // Intersections on rotated, remote boundaries can differ by a few ulps;
    // exact equality would falsely classify an unchanged boundary as clipped.
    let tolerance = coordinate_accuracy(a).max(coordinate_accuracy(b));
    Ok(edges.len() == 1
        && edges[0].start.distance(a) <= tolerance
        && edges[0].end.distance(b) <= tolerance)
}
fn coordinate_accuracy(p: Point) -> f64 {
    (p.x.abs().max(p.y.abs()) * f64::EPSILON * 8.).max(1e-14)
}
fn ring_edges(ring: &[Point]) -> impl Iterator<Item = [Point; 2]> + '_ {
    (0..ring.len()).filter_map(move |i| {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        (a != b).then_some([a, b])
    })
}
fn inside_rings(geometry: &CadFrameGeometry, rings: &[Vec<Point>]) -> Result<bool, String> {
    if rings.is_empty() {
        return Ok(false);
    }
    for ring in rings {
        for [a, b] in ring_edges(ring) {
            if !whole_edge(geometry, a, b)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
fn polygon(rings: &[Vec<Point>], origin: Point) -> Result<geo::Polygon<f64>, String> {
    let line = |ring: &Vec<Point>| {
        let mut points = ring
            .iter()
            .map(|p| geo::Coord {
                x: p.x - origin.x,
                y: p.y - origin.y,
            })
            .collect::<Vec<_>>();
        if points.first() != points.last()
            && let Some(first) = points.first().copied()
        {
            points.push(first);
        }
        geo::LineString::new(points)
    };
    let Some(outer) = rings.first() else {
        return Err("Invalid CAD fill boundary".into());
    };
    let result = geo::Polygon::new(line(outer), rings.iter().skip(1).map(line).collect());
    if !result.is_valid() {
        return Err("Invalid CAD fill boundary".into());
    }
    Ok(result)
}

const FILL_CLIP_ERROR: &str = "CAD fill clipping could not preserve the frame boundary";

/// The overlay kernel selects topology on an integer grid. Recover every
/// resulting vertex from analytic intersections/original vertices rather than
/// saving that grid's displaced coordinates. Ambiguous/sub-grid features are
/// explicitly unsupported; retaining the original drawing protects them.
struct ExactVertices {
    origin: Point,
    resolution: f64,
    buckets: HashMap<(i64, i64), Vec<Point>>,
}
impl ExactVertices {
    fn key(&self, p: Point) -> (i64, i64) {
        (
            ((p.x - self.origin.x) / self.resolution).floor() as i64,
            ((p.y - self.origin.y) / self.resolution).floor() as i64,
        )
    }
    fn nearby(&self, p: Point) -> Vec<Point> {
        let (x, y) = self.key(p);
        let mut result = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(points) = self.buckets.get(&(x + dx, y + dy)) {
                    result.extend(
                        points
                            .iter()
                            .copied()
                            .filter(|q| q.distance(p) <= self.resolution),
                    );
                }
            }
        }
        result
    }
    fn insert(&mut self, p: Point) -> Result<(), String> {
        if let Some(other) = self.nearby(p).into_iter().next() {
            if other.distance(p) <= coordinate_accuracy(other).max(coordinate_accuracy(p)) {
                return Ok(());
            }
            // Distinct retained features within the overlay grid cannot be
            // reliably reconstructed even if a component disappears entirely.
            return Err(FILL_CLIP_ERROR.into());
        }
        let key = self.key(p);
        self.buckets.entry(key).or_default().push(p);
        Ok(())
    }
    fn restore(&self, p: Point) -> Result<Point, String> {
        let nearby = self.nearby(p);
        if nearby.len() != 1 {
            return Err(FILL_CLIP_ERROR.into());
        }
        Ok(nearby[0])
    }
}
fn exact_vertices(
    rings: &[Vec<Point>],
    frame: &CadFrame,
    geometry: &CadFrameGeometry,
    subject: &geo::Polygon<f64>,
    clip: &geo::Polygon<f64>,
) -> Result<ExactVertices, String> {
    let origin = frame.points[0];
    let local = subject
        .exterior()
        .0
        .iter()
        .chain(subject.interiors().iter().flat_map(|line| &line.0))
        .chain(&clip.exterior().0)
        .map(|p| [p.x, p.y])
        .collect::<Vec<_>>();
    let adapter = i_float::adapter::FloatPointAdapter::<[f64; 2], f64>::with_iter(local.iter());
    let resolution = (adapter.inv_scale * 4.).max(coordinate_accuracy(origin) * 2.);
    let mut vertices = ExactVertices {
        origin,
        resolution,
        buckets: HashMap::new(),
    };
    for ring in rings {
        for [a, b] in ring_edges(ring) {
            if geometry.contains(a, 0.) {
                vertices.insert(a)?;
            }
            for edge in clipped_edges(geometry, a, b, None)? {
                vertices.insert(edge.start)?;
                vertices.insert(edge.end)?;
            }
        }
    }
    for &p in &frame.points {
        if subject.intersects(&geo::Point::new(p.x - origin.x, p.y - origin.y)) {
            vertices.insert(p)?;
        }
    }
    Ok(vertices)
}
fn has_intersection(
    geometry: &CadFrameGeometry,
    frame: &CadFrame,
    rings: &[Vec<Point>],
) -> Result<bool, String> {
    for ring in rings {
        for [a, b] in ring_edges(ring) {
            if geometry.contains(a, 0.) || !clipped_edges(geometry, a, b, None)?.is_empty() {
                return Ok(true);
            }
        }
    }
    let Some(origin) = frame.points.first().copied() else {
        return Ok(false);
    };
    let subject = polygon(rings, origin)?;
    // If the connected frame lies wholly in the fill, its boundary need not
    // cross any fill edge. This includes a frame lying inside a text box.
    Ok(frame
        .points
        .iter()
        .any(|p| subject.intersects(&geo::Point::new(p.x - origin.x, p.y - origin.y))))
}
fn path(
    spec: &DraftingSpec,
    geometry: &CadFrameGeometry,
    points: &[Point],
    arcs: &[Option<crate::model::ArcSegment>],
) -> Result<ClipResult, String> {
    if points.len() < 2 || !arcs.is_empty() && arcs.len() != points.len() - 1 {
        return Err("Invalid CAD path curve metadata".into());
    }
    let mut paths = Vec::<(Vec<Point>, Vec<Option<crate::model::ArcSegment>>)>::new();
    let mut changed = false;
    let mut fragment_count = 0usize;
    for (i, pair) in points.windows(2).enumerate() {
        let arc = arcs.get(i).copied().flatten();
        let pieces = clipped_edges(geometry, pair[0], pair[1], arc)?;
        changed |= pieces.len() != 1
            || pieces[0].start != pair[0]
            || pieces[0].end != pair[1]
            || pieces[0].arc != arc;
        for piece in pieces {
            fragment_count += 1;
            if fragment_count > 100_000 {
                return Err("CAD frame clipping exceeds the native geometry budget".into());
            }
            if let Some((nodes, curves)) = paths.last_mut()
                && nodes.last() == Some(&piece.start)
            {
                nodes.push(piece.end);
                curves.push(piece.arc);
            } else {
                paths.push((vec![piece.start, piece.end], vec![piece.arc]));
            }
        }
    }
    if !changed {
        return Ok(ClipResult {
            specs: vec![spec.clone()],
            changed: false,
        });
    }
    let specs = paths
        .into_iter()
        .map(|(points, arcs)| {
            let mut output = spec.clone();
            output.geometry = DraftingGeometry::Path { points, arcs };
            output
        })
        .collect();
    Ok(ClipResult {
        specs,
        changed: true,
    })
}
fn fill(
    spec: &DraftingSpec,
    frame: &CadFrame,
    geometry: &CadFrameGeometry,
    rings: &[Vec<Point>],
) -> Result<ClipResult, String> {
    if inside_rings(geometry, rings)? {
        return Ok(ClipResult {
            specs: vec![spec.clone()],
            changed: false,
        });
    }
    if !has_intersection(geometry, frame, rings)? {
        return Ok(ClipResult {
            specs: vec![],
            changed: true,
        });
    }
    if geometry
        .segments
        .iter()
        .any(|segment| matches!(segment, CurveSegment::Arc { .. }))
    {
        return Err(
            "Partially clipped fills with curved CAD frames cannot be exploded without flattening"
                .into(),
        );
    }
    let origin = frame.points[0];
    let subject = polygon(rings, origin)?;
    let clip = polygon(&[frame.points.clone()], origin)?;
    let exact = exact_vertices(rings, frame, geometry, &subject, &clip)?;
    let result = subject.intersection(&clip);
    if result.0.is_empty() && exact.buckets.values().map(Vec::len).sum::<usize>() >= 3 {
        // A quantized-away region must never masquerade as ordinary outside-
        // frame filtering. Degenerate multi-contact cases are conservatively
        // reviewed as unsupported as well; the source remains available.
        return Err(FILL_CLIP_ERROR.into());
    }
    let mut specs = Vec::new();
    for output_polygon in result.0 {
        if output_polygon.unsigned_area() == 0. {
            continue;
        }
        let ring = |line: &geo::LineString<f64>| {
            line.0
                .iter()
                .map(|p| exact.restore(Point::new(p.x + origin.x, p.y + origin.y)))
                .collect::<Result<Vec<_>, String>>()
        };
        let mut rings = vec![ring(output_polygon.exterior())?];
        rings.extend(
            output_polygon
                .interiors()
                .iter()
                .map(ring)
                .collect::<Result<Vec<_>, _>>()?,
        );
        // Validate the restored analytic vertices, not the grid coordinates.
        polygon(&rings, origin)?;
        if !inside_rings(geometry, &rings)? {
            return Err(FILL_CLIP_ERROR.into());
        }
        let mut output = spec.clone();
        output.geometry = DraftingGeometry::Fill { rings };
        specs.push(output);
        if specs.len() > 100_000 {
            return Err("CAD frame clipping exceeds the native geometry budget".into());
        }
    }
    Ok(ClipResult {
        specs,
        changed: true,
    })
}
pub(super) fn clip(
    spec: &DraftingSpec,
    frame: &CadFrame,
    geometry: &CadFrameGeometry,
) -> Result<ClipResult, String> {
    match &spec.geometry {
        DraftingGeometry::Annotation { .. }
        | DraftingGeometry::Spline { .. }
        | DraftingGeometry::GridElement { .. } => {
            Err("Native annotations are not CAD explode primitives".into())
        }
        DraftingGeometry::Path { points, arcs } => path(spec, geometry, points, arcs),
        DraftingGeometry::Fill { rings } => fill(spec, frame, geometry, rings),
        DraftingGeometry::Point { position } => Ok(ClipResult {
            specs: if geometry.contains(*position, 0.) {
                vec![spec.clone()]
            } else {
                vec![]
            },
            changed: !geometry.contains(*position, 0.),
        }),
        DraftingGeometry::Text {
            position,
            text,
            height,
            angle_degrees,
            width_factor,
        } => {
            // Use the native text object's declared conservative layout box;
            // exact CAD glyph metrics are not available in the model layer.
            let width = height
                * width_factor
                * (text
                    .lines()
                    .map(|s| s.chars().count())
                    .max()
                    .unwrap_or(1)
                    .max(1) as f64);
            let depth = height * (text.lines().count().max(1) as f64) * 1.25;
            let (sin, cos) = angle_degrees.to_radians().sin_cos();
            let ring = vec![(0., 0.), (width, 0.), (width, depth), (0., depth)]
                .into_iter()
                .map(|(x, y)| {
                    Point::new(
                        position.x + x * cos - y * sin,
                        position.y + x * sin + y * cos,
                    )
                })
                .collect::<Vec<_>>();
            let rings = vec![ring];
            if inside_rings(geometry, &rings)? {
                return Ok(ClipResult {
                    specs: vec![spec.clone()],
                    changed: false,
                });
            }
            if !has_intersection(geometry, frame, &rings)? {
                return Ok(ClipResult {
                    specs: vec![],
                    changed: true,
                });
            }
            Err("Partially clipped CAD text cannot be exploded without changing the text".into())
        }
    }
}

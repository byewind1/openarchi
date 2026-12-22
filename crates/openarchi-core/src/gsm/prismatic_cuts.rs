// Polygon cutters are true solids, extruded far enough to cover the current
// body's extent. Bounds limit the infinite tool only, never replace its shape.
struct PrismaticCut {
    rings: Vec<Vec<[f64; 2]>>,
    direction: DVec3,
    transform: DMat4,
    start_distance: Option<f64>,
    end_distance: Option<f64>,
    intersection: bool,
}
impl Vm<'_> {
    fn evaluate_boolean(
        &mut self,
        a: &[[[f64; 3]; 3]],
        b: &[[[f64; 3]; 3]],
        op: manifold_rust::types::OpType,
    ) -> Result<Vec<[[f64; 3]; 3]>, String> {
        self.boolean_operations += 1;
        if self.boolean_operations > 64 {
            return Err("GDL_BOOLEAN_OPERATION_BUDGET".into());
        }
        super::boolean::boolean_limited(
            a,
            b,
            op,
            self.deadline
                .min(std::time::Instant::now() + std::time::Duration::from_secs(3)),
        )
    }
    fn parse_prismatic_cut(
        &mut self,
        op: &str,
        args: &str,
        v: &Values,
        t: DMat4,
    ) -> Result<PrismaticCut, String> {
        let n = self.numeric_arguments(args, v)?;
        if op == "CUTFORM" || op == "CUTFORM{2}" {
            if n.len() < 7
                || n[0] < 3.
                || n[0] > 16384.
                || n[0].fract() != 0.
                || n[1] != 1.
                || n[2].fract() != 0.
                || !(0. ..=511.).contains(&n[2])
            {
                return Err("GDL_CUTFORM_ARGUMENTS_OR_METHOD".into());
            }
            let status = n[2] as u32;
            let stride = if status & 256 != 0 { 4 } else { 3 };
            if n.len() != 7 + stride * n[0] as usize || status & 24 == 8 {
                return Err("GDL_CUTFORM_ARGUMENTS_OR_EXTENT".into());
            }
            let direction = DVec3::new(n[3], n[4], n[5])
                .try_normalize()
                .ok_or("GDL_CUT_DIRECTION")?;
            if direction.z.abs() < 1e-12 || t.determinant().abs() < 1e-18 {
                return Err("GDL_CUT_DIRECTION_OR_TRANSFORM".into());
            }
            let records = n[7..]
                .chunks_exact(stride)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect::<Vec<_>>();
            let rings = super::polygon::contours(&records, self.resolution)?
                .into_iter()
                .map(|c| c.points)
                .collect::<Vec<_>>();
            if rings.is_empty() || rings.iter().any(|r| r.len() < 3) {
                return Err("GDL_CUT_POLYGON".into());
            }
            let (start_distance, end_distance) = match status & 24 {
                0 => {
                    if n[6] == 0. {
                        return Err("GDL_CUTFORM_ZERO_EXTENT".into());
                    }
                    (Some(0f64.min(n[6])), Some(0f64.max(n[6])))
                }
                16 => (None, Some(n[6])),
                24 => (None, None),
                _ => unreachable!(),
            };
            return Ok(PrismaticCut {
                rings,
                direction,
                transform: t,
                start_distance,
                end_distance,
                intersection: status & 32 != 0,
            });
        }
        let head = if op == "CUTPOLYA" { 3 } else { 1 };
        let stride = if op == "CUTPOLYA" { 3 } else { 2 };
        if n.len() < head || n[0] < 2. || n[0] > 16384. || n[0].fract() != 0. {
            return Err("GDL_CUTPOLY_ARGUMENTS".into());
        }
        let tail = head + stride * n[0] as usize;
        if n.len() != tail && n.len() != tail + 3 {
            return Err("GDL_CUTPOLY_ARGUMENTS".into());
        }
        if op == "CUTPOLYA" && (n[1].fract() != 0. || !(0. ..=3.).contains(&n[1])) {
            return Err("GDL_CUTPOLYA_STATUS".into());
        }
        let direction = if n.len() == tail {
            DVec3::Z
        } else {
            DVec3::new(n[tail], n[tail + 1], n[tail + 2])
                .try_normalize()
                .ok_or("GDL_CUT_DIRECTION")?
        };
        if direction.z.abs() < 1e-12 || t.determinant().abs() < 1e-18 {
            return Err("GDL_CUT_DIRECTION_OR_TRANSFORM".into());
        }
        let records = if stride == 2 {
            n[head..tail]
                .chunks_exact(2)
                .flat_map(|p| [p[0], p[1], 15.])
                .collect::<Vec<_>>()
        } else {
            n[head..tail].to_vec()
        };
        let rings = super::polygon::contours(&records, self.resolution)?
            .into_iter()
            .map(|c| c.points)
            .collect::<Vec<_>>();
        if rings.is_empty() || rings.iter().any(|r| r.len() < 3) {
            return Err("GDL_CUT_POLYGON".into());
        }
        Ok(PrismaticCut {
            rings,
            direction,
            transform: t,
            start_distance: if op == "CUTPOLYA" && n[2] != 0. {
                Some(n[2])
            } else {
                None
            },
            end_distance: None,
            intersection: false,
        })
    }
}
fn prism_cut_mesh(
    cut: &PrismaticCut,
    source: &[[[f64; 3]; 3]],
) -> Result<Vec<[[f64; 3]; 3]>, String> {
    let inverse = cut.transform.inverse();
    let bound = source
        .iter()
        .flatten()
        .map(|p| inverse.transform_point3(DVec3::from_array(*p)).length())
        .fold(1., f64::max)
        + cut
            .rings
            .iter()
            .flatten()
            .map(|p| p[0].hypot(p[1]))
            .fold(1., f64::max)
        + cut.start_distance.unwrap_or(0.).abs()
        + cut.end_distance.unwrap_or(0.).abs()
        + 1.;
    if !bound.is_finite() {
        return Err("GDL_CUT_NONFINITE_BOUNDS".into());
    }
    let lower = cut.start_distance.unwrap_or(-bound * 2.);
    let upper = cut.end_distance.unwrap_or(bound * 2.);
    let line = |r: &Vec<[f64; 2]>| {
        geo::LineString::from(r.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>())
    };
    let poly = geo::Polygon::new(
        line(&cut.rings[0]),
        cut.rings[1..].iter().map(line).collect(),
    );
    use geo::{Area, Validation};
    if !poly.is_valid() || poly.unsigned_area() < 1e-12 {
        return Err("GDL_CUT_INVALID_POLYGON".into());
    }
    let mut triangles = Vec::new();
    let point = |p: [f64; 2], distance: f64| DVec3::new(p[0], p[1], 0.) + cut.direction * distance;
    for mut tri in crate::derived_geometry::triangulate_with_boundary(&poly) {
        let a = tri[1] - tri[0];
        let b = tri[2] - tri[0];
        if a.x * b.y - a.y * b.x < 0. {
            tri.swap(1, 2);
        }
        let mut bottom = tri.map(|p| point([p.x, p.y], lower));
        bottom.swap(1, 2);
        triangles.push(bottom);
        triangles.push(tri.map(|p| point([p.x, p.y], upper)));
    }
    for (i, ring) in cut.rings.iter().enumerate() {
        let signed = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .take(ring.len())
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum::<f64>();
        let mut ring = ring.clone();
        if (signed > 0.) != (i == 0) {
            ring.reverse();
        }
        for (a, b) in ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .take(ring.len())
        {
            let a = point(*a, lower);
            let b = point(*b, lower);
            let c = b + cut.direction * (upper - lower);
            let d = a + cut.direction * (upper - lower);
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
    }
    let reverse = (cut.direction.z < 0.) != (cut.transform.determinant() < 0.);
    Ok(triangles
        .into_iter()
        .map(|tri| {
            let mut tri = tri.map(|p| cut.transform.transform_point3(p).to_array());
            if reverse {
                tri.swap(1, 2);
            }
            tri
        })
        .collect())
}

// PLANE_ bodies are intentionally open surfaces. Subtract each convex part of
// the cutter in local coordinates, retaining outside fragments without adding
// a solid cap or inventing thickness. Nonplanar open meshes remain unsupported.
fn coplanar_surface(source: &[[[f64; 3]; 3]]) -> bool {
    let Some((origin, normal)) = source.iter().find_map(|t| {
        let [a, b, c] = t.map(DVec3::from_array);
        (b - a).cross(c - a).try_normalize().map(|n| (a, n))
    }) else {
        return false;
    };
    source
        .iter()
        .flatten()
        .all(|p| (DVec3::from_array(*p) - origin).dot(normal).abs() < 1e-9)
}
fn subtract_planar_surface(
    cut: &PrismaticCut,
    source: &[[[f64; 3]; 3]],
) -> Result<Vec<[[f64; 3]; 3]>, String> {
    if let Some(result) = subtract_transverse_surface(cut, source)? {
        return Ok(result);
    }
    if cut.intersection || cut.end_distance.is_some() {
        return Err("GDL_PARALLEL_SURFACE_CUTFORM_EXTENT_UNVERIFIED".into());
    }
    let line = |r: &Vec<[f64; 2]>| {
        geo::LineString::from(r.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>())
    };
    let poly = geo::Polygon::new(
        line(&cut.rings[0]),
        cut.rings[1..].iter().map(line).collect(),
    );
    use geo::{Area, Validation};
    if !poly.is_valid() || poly.unsigned_area() < 1e-12 {
        return Err("GDL_CUT_INVALID_POLYGON".into());
    }
    let inverse = cut.transform.inverse();
    let mut pieces = source
        .iter()
        .map(|t| {
            t.iter()
                .map(|p| inverse.transform_point3(DVec3::from_array(*p)))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    for mut tri in crate::derived_geometry::triangulate_with_boundary(&poly) {
        let a = tri[1] - tri[0];
        let b = tri[2] - tri[0];
        if a.x * b.y - a.y * b.x < 0. {
            tri.swap(1, 2);
        }
        let points = tri.map(|p| DVec3::new(p.x, p.y, 0.));
        let mut planes = Vec::new();
        for i in 0..3 {
            let a = points[i];
            let b = points[(i + 1) % 3];
            let normal = (cut.direction.cross(b - a) * cut.direction.z.signum()).normalize();
            planes.push((normal, normal.dot(a)));
        }
        if let Some(d) = cut.start_distance {
            planes.push((
                DVec3::Z * cut.direction.z.signum(),
                cut.direction.z.abs() * d,
            ));
        }
        let mut outside = Vec::new();
        for mut remaining in pieces {
            for &(normal, offset) in &planes {
                let (inside, fragment) = partition_surface_polygon(&remaining, normal, offset);
                if fragment.len() >= 3 {
                    outside.push(fragment);
                }
                remaining = inside;
                if remaining.len() < 3 {
                    break;
                }
            }
        }
        if outside.len() > 100000 {
            return Err("GDL_GEOMETRY_BUDGET".into());
        }
        pieces = outside;
    }
    let mut result = Vec::new();
    for piece in pieces {
        for i in 1..piece.len() - 1 {
            let tri = [piece[0], piece[i], piece[i + 1]];
            if (tri[1] - tri[0]).cross(tri[2] - tri[0]).length_squared() < 1e-24 {
                continue;
            }
            if result.len() >= 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            result.push(tri.map(|p| cut.transform.transform_point3(p).to_array()));
        }
    }
    Ok(result)
}
fn subtract_transverse_surface(
    cut: &PrismaticCut,
    source: &[[[f64; 3]; 3]],
) -> Result<Option<Vec<[[f64; 3]; 3]>>, String> {
    use geo::{BooleanOps, Validation};
    let inverse = cut.transform.inverse();
    let triangles = source
        .iter()
        .map(|t| t.map(|p| inverse.transform_point3(DVec3::from_array(p))))
        .collect::<Vec<_>>();
    let Some((o, n)) = triangles.iter().find_map(|t| {
        let u = (t[1] - t[0]).try_normalize()?;
        let n = u.cross(t[2] - t[0]).try_normalize()?;
        Some((t[0], n))
    }) else {
        return Ok(Some(Vec::new()));
    };
    let divisor = n.dot(cut.direction);
    if divisor.abs() < 1e-10 {
        return Ok(None);
    }
    // Choose a stable plane basis independent of the input triangulation.
    // Axis-aligned panels retain exact XY/XZ/YZ coordinates through clipping.
    let axis = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        DVec3::X
    } else if n.y.abs() <= n.z.abs() {
        DVec3::Y
    } else {
        DVec3::Z
    };
    let u = (axis - n * n.dot(axis)).normalize();
    let w = n.cross(u);
    let xy = |p: DVec3| {
        let d = p - o;
        geo::Coord {
            x: d.dot(u),
            y: d.dot(w),
        }
    };
    let xyz = |p: geo::Coord| o + u * p.x + w * p.y;
    let polygons = triangles
        .iter()
        .map(|t| {
            geo::Polygon::new(
                geo::LineString::new(t.iter().map(|p| xy(*p)).collect()),
                Vec::new(),
            )
        })
        .collect::<Vec<_>>();
    let surface = geo::algorithm::bool_ops::unary_union(&polygons);
    let project = |ring: &Vec<[f64; 2]>| {
        geo::LineString::new(
            ring.iter()
                .map(|p| {
                    let base = DVec3::new(p[0], p[1], 0.);
                    xy(base + cut.direction * n.dot(o - base) / divisor)
                })
                .collect(),
        )
    };
    let cutter = geo::Polygon::new(
        project(&cut.rings[0]),
        cut.rings[1..].iter().map(project).collect(),
    );
    if !cutter.is_valid() {
        return Err("GDL_CUT_INVALID_POLYGON".into());
    }
    let mut cutter = geo::MultiPolygon::new(vec![cutter]);
    for (distance, side) in [(cut.start_distance, 1.), (cut.end_distance, -1.)] {
        let Some(distance) = distance else {
            continue;
        };
        let (mut lo, mut hi) = (
            geo::Coord {
                x: f64::INFINITY,
                y: f64::INFINITY,
            },
            geo::Coord {
                x: f64::NEG_INFINITY,
                y: f64::NEG_INFINITY,
            },
        );
        for p in triangles.iter().flatten().map(|p| xy(*p)) {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
        }
        let margin = (hi.x - lo.x).max(hi.y - lo.y).max(1.);
        let bound = [
            geo::Coord {
                x: lo.x - margin,
                y: lo.y - margin,
            },
            geo::Coord {
                x: hi.x + margin,
                y: lo.y - margin,
            },
            geo::Coord {
                x: hi.x + margin,
                y: hi.y + margin,
            },
            geo::Coord {
                x: lo.x - margin,
                y: hi.y + margin,
            },
        ]
        .map(xyz);
        let (half, _) = partition_surface_polygon(
            &bound,
            DVec3::Z * cut.direction.z.signum() * side,
            cut.direction.z.abs() * distance * side,
        );
        if half.len() < 3 {
            return Ok(Some(if cut.intersection {
                Vec::new()
            } else {
                source.to_vec()
            }));
        }
        cutter = cutter.intersection(&geo::Polygon::new(
            geo::LineString::new(half.into_iter().map(xy).collect()),
            Vec::new(),
        ));
    }
    let result = if cut.intersection {
        surface.intersection(&cutter)
    } else {
        surface.difference(&cutter)
    };
    if !result.is_valid() {
        return Err("GDL_CUT_INVALID_RESULT".into());
    }
    let mut output = Vec::new();
    for polygon in &result {
        for tri in crate::derived_geometry::triangulate_with_boundary(polygon) {
            let mut tri = tri.map(xyz);
            if (tri[1] - tri[0]).cross(tri[2] - tri[0]).dot(n) < 0. {
                tri.swap(1, 2);
            }
            output.push(tri.map(|p| cut.transform.transform_point3(p).to_array()));
            if output.len() > 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
        }
    }
    Ok(Some(output))
}
fn partition_surface_polygon(
    points: &[DVec3],
    normal: DVec3,
    offset: f64,
) -> (Vec<DVec3>, Vec<DVec3>) {
    let mut inside = Vec::new();
    let mut outside = Vec::new();
    if points.is_empty() {
        return (inside, outside);
    }
    for (a, b) in points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
    {
        let da = normal.dot(*a) - offset;
        let db = normal.dot(*b) - offset;
        if da >= -1e-12 {
            inside.push(*a);
        } else {
            outside.push(*a);
        }
        if (da >= -1e-12) != (db >= -1e-12) {
            let p = *a + (*b - *a) * (da / (da - db));
            inside.push(p);
            outside.push(p);
        }
    }
    for p in [&mut inside, &mut outside] {
        p.dedup_by(|a, b| a.distance_squared(*b) < 1e-24);
        if p.len() > 1 && p[0].distance_squared(*p.last().unwrap()) < 1e-24 {
            p.pop();
        }
    }
    (inside, outside)
}

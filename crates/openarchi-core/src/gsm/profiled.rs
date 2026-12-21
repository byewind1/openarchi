// Original polygon section construction. Attribute references are retained as
// unbound until the display adapter can resolve them; never guessed by index.
impl Vm<'_> {
    fn profile_primitive(
        &mut self,
        op: &str,
        args: &str,
        v: &Values,
        t: DMat4,
        plan: bool,
    ) -> Result<bool, String> {
        if ![
            "CPRISM_{2}",
            "SLAB",
            "SLAB_",
            "CSLAB_",
            "FPRISM_",
            "HPRISM_",
        ]
        .contains(&op)
        {
            return Ok(false);
        }
        if plan {
            return Err("GDL_3D_COMMAND_IN_2D".into());
        }
        let n = self.numeric_arguments(args, v)?;
        let attributed = ["CPRISM_{2}", "CSLAB_", "FPRISM_", "HPRISM_"].contains(&op);
        let offset = if op == "FPRISM_" || op == "HPRISM_" {
            4
        } else if attributed {
            3
        } else {
            0
        };
        let head = if op == "HPRISM_" {
            5
        } else if op == "FPRISM_" {
            4
        } else {
            2
        };
        let stride = if op == "CPRISM_{2}" {
            5
        } else if op == "SLAB" {
            3
        } else if op == "SLAB_" || op == "CSLAB_" {
            4
        } else {
            3
        };
        if n.len() < offset + head
            || n[offset] < 3.
            || n[offset] > 16384.
            || n[offset].fract() != 0.
            || n.len() != offset + head + stride * n[offset] as usize
        {
            return Err("GDL_PROFILE_ARGUMENTS".into());
        }
        let height = n[offset + 1];
        if height == 0. {
            return Err("GDL_DEGENERATE_PROFILE_HEIGHT".into());
        }
        let mut sections = Vec::new();
        if op == "CPRISM_{2}" {
            let mut rings = Vec::<Vec<(DVec3, f64)>>::new();
            let mut ring = Vec::<(DVec3, f64)>::new();
            for p in n[offset + head..].chunks_exact(stride) {
                if p[3].fract() != 0. || p[3] < -1. || p[3] >= 128. || p[2].abs() >= 90. {
                    return Err("GDL_SLOPED_PROFILE_STATUS_OR_ANGLE".into());
                }
                if p[3] == -1. {
                    if ring.last().is_some_and(|(q, _)| q.x == p[0] && q.y == p[1]) {
                        ring.pop();
                    }
                    if ring
                        .first()
                        .is_some_and(|(q, _)| q.x == p[0] && q.y == p[1])
                    {
                    } else {
                        ring.push((DVec3::new(p[0], p[1], height), p[2]));
                    }
                    rings.push(std::mem::take(&mut ring));
                } else {
                    ring.push((DVec3::new(p[0], p[1], height), p[2]));
                }
            }
            if !ring.is_empty() {
                rings.push(ring);
            }
            let top = rings
                .iter()
                .map(|r| r.iter().map(|(p, _)| *p).collect::<Vec<_>>())
                .collect::<Vec<_>>();
            let mut bottom = Vec::new();
            for (i, ring) in rings.iter().enumerate() {
                let points = ring.iter().map(|(p, _)| *p).collect::<Vec<_>>();
                let area = profile_area(&points);
                let sign = if area > 0. { 1. } else { -1. };
                let side = if i == 0 { sign } else { -sign };
                let distances = ring
                    .iter()
                    .map(|(_, angle)| -height * angle.to_radians().tan() * side)
                    .collect::<Vec<_>>();
                let mut lower = offset_profile(&points, &distances)?;
                for p in &mut lower {
                    p.z = 0.;
                }
                bottom.push(lower);
            }
            sections.push(bottom);
            sections.push(top);
        } else if op == "SLAB" || op == "SLAB_" || op == "CSLAB_" {
            let mut rings = Vec::new();
            let mut ring = Vec::new();
            for p in n[offset + head..].chunks_exact(stride) {
                let point = DVec3::new(p[0], p[1], p[2]);
                if stride == 4 && (p[3].fract() != 0. || p[3] < -1. || p[3] >= 128.) {
                    return Err("GDL_SLAB_STATUS_UNVERIFIED".into());
                }
                if stride == 4 && p[3] == -1. {
                    if ring.first() != Some(&point) {
                        ring.push(point);
                    }
                    rings.push(std::mem::take(&mut ring));
                } else {
                    ring.push(point);
                }
            }
            if !ring.is_empty() {
                rings.push(ring);
            }
            let top = rings
                .iter()
                .map(|r| r.iter().map(|p| *p + DVec3::Z * height).collect::<Vec<_>>())
                .collect::<Vec<_>>();
            sections.push(rings);
            sections.push(top);
        } else {
            let angle = n[offset + 2];
            let hill = n[offset + 3];
            if height <= 0.
                || hill < 0.
                || hill > height
                || !(0. ..90.).contains(&angle)
                || op == "HPRISM_" && n[offset + 4] != 0. && n[offset + 4] != 1.
            {
                return Err(format!(
                    "GDL_HILL_ARGUMENTS: thickness={height}, hill={hill}, angle={angle}"
                ));
            }
            let rings = super::polygon::contours(&n[offset + head..], self.resolution)?
                .into_iter()
                .map(|c| {
                    // Explicit trigonometric paths may repeat a junction by
                    // less than 1 pm. Remove only those coincident vertices,
                    // before offsetting all sections with the same topology.
                    let mut ring = Vec::<DVec3>::new();
                    for p in c.points {
                        let p = DVec3::new(p[0], p[1], 0.);
                        if ring
                            .last()
                            .is_none_or(|last| last.distance_squared(p) > 1e-24)
                        {
                            ring.push(p);
                        }
                    }
                    if ring.len() > 1 && ring[0].distance_squared(*ring.last().unwrap()) <= 1e-24 {
                        ring.pop();
                    }
                    ring
                })
                .collect::<Vec<_>>();
            sections.push(rings.clone());
            let levels = if hill == 0. {
                vec![(0., height)]
            } else if angle == 0. {
                let count = self.resolution.sides(hill)?;
                std::iter::once(0.)
                    .chain(
                        (0..count)
                            .map(|i| (i as f64 + 0.5) * std::f64::consts::TAU / count as f64)
                            .take_while(|a| *a < std::f64::consts::FRAC_PI_2),
                    )
                    .chain(std::iter::once(std::f64::consts::FRAC_PI_2))
                    .map(|a| (hill * (1. - a.cos()), height - hill + hill * a.sin()))
                    .collect::<Vec<_>>()
            } else {
                vec![
                    (0., height - hill),
                    (hill / angle.to_radians().tan(), height),
                ]
            };
            for (distance, z) in levels {
                let mut section = Vec::new();
                for (i, ring) in rings.iter().enumerate() {
                    let sign = if profile_area(ring) > 0. { 1. } else { -1. };
                    let inward = if i == 0 { sign } else { -sign };
                    let mut r = offset_hill_profile(ring, distance * inward)?;
                    for p in &mut r {
                        p.z = z;
                    }
                    section.push(r);
                }
                sections.push(section);
            }
        }
        if height < 0. {
            sections.reverse();
        }
        let saved_material = self.current_material;
        if attributed {
            let mut materials = Vec::new();
            for index in &n[..offset] {
                materials.push(self.resolve_material(*index)?);
            }
            self.current_material = uniform_material(materials.into_iter())?;
        }
        let result = self.profile_sections(t, &sections);
        self.current_material = saved_material;
        result?;
        if attributed {
            let warning = "GDL_PROFILE_ATTRIBUTES_BINDING_REQUIRED".to_owned();
            if !self.output.warnings.contains(&warning) {
                self.output.warnings.push(warning);
            }
        }
        Ok(true)
    }
    fn profile_sections(&mut self, t: DMat4, sections: &[Vec<Vec<DVec3>>]) -> Result<(), String> {
        for section in sections {
            if !collapsed_profile(section) {
                profile_polygon(section)?;
            }
        }
        for section in sections.windows(2) {
            if section[0].len() != section[1].len() {
                return Err("GDL_PROFILE_TOPOLOGY".into());
            }
            for (i, (a, b)) in section[0].iter().zip(&section[1]).enumerate() {
                if a.len() != b.len() || a.len() < 3 {
                    return Err("GDL_PROFILE_TOPOLOGY".into());
                }
                let area = if profile_area(a).abs() < 1e-12 {
                    profile_area(b)
                } else {
                    profile_area(a)
                };
                let reverse = (area < 0.) != (i != 0);
                for j in 0..a.len() {
                    let k = (j + 1) % a.len();
                    let mut quad = [a[j], a[k], b[k], b[j]];
                    if reverse {
                        quad.reverse();
                    }
                    self.surface_quad(t, quad)?;
                }
            }
        }
        for (section, bottom) in [
            (sections.first().unwrap(), true),
            (sections.last().unwrap(), false),
        ] {
            if collapsed_profile(section) {
                continue;
            }
            let poly = profile_polygon(section)?;
            let p0 = section[0][0];
            let u = section[0]
                .iter()
                .skip(1)
                .find(|p| p.distance_squared(p0) > 1e-24)
                .map(|p| *p - p0)
                .ok_or("GDL_DEGENERATE_PROFILE")?;
            let n = section[0]
                .iter()
                .skip(2)
                .find_map(|p| u.cross(*p - p0).try_normalize())
                .ok_or("GDL_DEGENERATE_PROFILE")?;
            if n.z.abs() < 1e-10 {
                return Err("GDL_PROFILE_VERTICAL_CAP".into());
            }
            if section
                .iter()
                .flatten()
                .any(|p| n.dot(*p - p0).abs() > 1e-7)
            {
                return Err("GDL_PROFILE_NONPLANAR_CAP".into());
            }
            for tri in crate::derived_geometry::triangulate_with_boundary(&poly) {
                let mut tri = tri.map(|p| {
                    [
                        p.x,
                        p.y,
                        p0.z - (n.x * (p.x - p0.x) + n.y * (p.y - p0.y)) / n.z,
                    ]
                });
                let [a, b, c] = tri.map(DVec3::from_array);
                if ((b - a).cross(c - a).z < 0.) != bottom {
                    tri.swap(1, 2);
                }
                self.push_triangle(t, tri)?;
            }
        }
        // SLAB permits negative height; all generated faces must still point out.
        Ok(())
    }
}
fn profile_area(r: &[DVec3]) -> f64 {
    r.iter()
        .zip(r.iter().cycle().skip(1))
        .take(r.len())
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum()
}
fn collapsed_profile(section: &[Vec<DVec3>]) -> bool {
    if section.len() != 1 || section[0].is_empty() {
        return false;
    }
    let points = &section[0];
    let origin = points[0];
    let Some(direction) = points
        .iter()
        .max_by(|a, b| {
            a.distance_squared(origin)
                .total_cmp(&b.distance_squared(origin))
        })
        .and_then(|p| (*p - origin).try_normalize())
    else {
        return true;
    };
    points
        .iter()
        .all(|p| direction.cross(*p - origin).length() < 1e-9)
}
fn profile_polygon(rings: &[Vec<DVec3>]) -> Result<geo::Polygon, String> {
    if rings.is_empty() || rings.iter().any(|r| r.len() < 3) {
        return Err("GDL_PROFILE_TOPOLOGY".into());
    }
    let line = |r: &Vec<DVec3>| {
        let mut clean = Vec::<(f64, f64)>::new();
        for p in r {
            if clean
                .last()
                .is_none_or(|q| (p.x - q.0).hypot(p.y - q.1) > 1e-12)
            {
                clean.push((p.x, p.y));
            }
        }
        if clean.len() > 1
            && (clean[0].0 - clean.last().unwrap().0).hypot(clean[0].1 - clean.last().unwrap().1)
                <= 1e-12
        {
            clean.pop();
        }
        geo::LineString::from(clean)
    };
    let poly = geo::Polygon::new(line(&rings[0]), rings[1..].iter().map(line).collect());
    use geo::{Area, Validation};
    if !poly.is_valid() || poly.unsigned_area() < 1e-12 {
        return Err("GDL_PROFILE_INVALID_POLYGON".into());
    }
    Ok(poly)
}
fn offset_profile(r: &[DVec3], distance: &[f64]) -> Result<Vec<DVec3>, String> {
    if r.len() < 3 || distance.len() != r.len() {
        return Err("GDL_PROFILE_TOPOLOGY".into());
    }
    let mut output = Vec::new();
    for i in 0..r.len() {
        let previous = (i + r.len() - 1) % r.len();
        let next = (i + 1) % r.len();
        let u = (r[i] - r[previous])
            .truncate()
            .try_normalize()
            .ok_or("GDL_PROFILE_ZERO_EDGE")?;
        let v = (r[next] - r[i])
            .truncate()
            .try_normalize()
            .ok_or("GDL_PROFILE_ZERO_EDGE")?;
        let a = glam::DVec2::new(-u.y, u.x);
        let b = glam::DVec2::new(-v.y, v.x);
        let determinant = a.x * b.y - a.y * b.x;
        let shift = if determinant.abs() < 1e-12 {
            if a.dot(b) < 0. || (distance[previous] - distance[i]).abs() > 1e-9 {
                return Err("GDL_PROFILE_PARALLEL_OFFSETS".into());
            }
            a * distance[i]
        } else {
            glam::DVec2::new(
                (distance[previous] * b.y - a.y * distance[i]) / determinant,
                (a.x * distance[i] - distance[previous] * b.x) / determinant,
            )
        };
        output.push(r[i] + shift.extend(0.));
    }
    Ok(output)
}

// Convex inward offsets use intersected edge half-planes, so disappearing
// rounded-corner segments collapse onto the remaining support vertices rather
// than reversing and generating a self-intersecting top section. The original
// vertex count stays fixed for the shared loft; caps remove coincident points.
fn offset_hill_profile(r: &[DVec3], distance: f64) -> Result<Vec<DVec3>, String> {
    use glam::DVec2;
    if r.len() < 3 {
        return Err("GDL_PROFILE_TOPOLOGY".into());
    }
    let orientation = if profile_area(r) > 0. { 1. } else { -1. };
    let inward = distance * orientation;
    if inward <= 0. {
        return offset_profile(r, &vec![distance; r.len()]);
    }
    let mut normals = Vec::new();
    for i in 0..r.len() {
        let edge = (r[(i + 1) % r.len()] - r[i])
            .truncate()
            .try_normalize()
            .ok_or("GDL_PROFILE_ZERO_EDGE")?;
        normals.push(DVec2::new(-edge.y, edge.x) * orientation);
    }
    let convex = (0..r.len()).all(|i| {
        let a = (r[(i + 1) % r.len()] - r[i]).truncate();
        let b = (r[(i + 2) % r.len()] - r[(i + 1) % r.len()]).truncate();
        orientation * a.perp_dot(b) >= -1e-12
    });
    if !convex {
        return offset_profile(r, &vec![distance; r.len()]);
    }
    let mut polygon = r.iter().map(|p| p.truncate()).collect::<Vec<_>>();
    for (i, normal) in normals.iter().enumerate() {
        let base = r[i].truncate();
        let signed = |p: DVec2| normal.dot(p - base) - inward;
        let mut next = Vec::new();
        for j in 0..polygon.len() {
            let a = polygon[j];
            let b = polygon[(j + 1) % polygon.len()];
            let da = signed(a);
            let db = signed(b);
            let a_inside = da >= -1e-12;
            let b_inside = db >= -1e-12;
            if a_inside
                && next
                    .last()
                    .is_none_or(|p: &DVec2| p.distance_squared(a) > 1e-24)
            {
                next.push(a);
            }
            if a_inside != b_inside {
                let intersection = a + (b - a) * (da / (da - db));
                if next
                    .last()
                    .is_none_or(|p| p.distance_squared(intersection) > 1e-24)
                {
                    next.push(intersection);
                }
            }
        }
        if next.len() > 1 && next[0].distance_squared(*next.last().unwrap()) <= 1e-24 {
            next.pop();
        }
        if next.is_empty() {
            return Err("GDL_PROFILE_OFFSET_COLLAPSED_BEYOND_RIDGE".into());
        }
        polygon = next;
    }
    let candidates = offset_profile(r, &vec![distance; r.len()])?;
    let mut result = Vec::new();
    for i in 0..r.len() {
        let p = candidates[i].truncate();
        let feasible = normals
            .iter()
            .enumerate()
            .all(|(j, n)| n.dot(p - r[j].truncate()) >= inward - 1e-12);
        let q = if feasible {
            p
        } else {
            let outward = -(normals[(i + r.len() - 1) % r.len()] + normals[i]);
            *polygon
                .iter()
                .max_by(|a, b| outward.dot(**a).total_cmp(&outward.dot(**b)))
                .ok_or("GDL_PROFILE_OFFSET_EMPTY")?
        };
        result.push(DVec3::new(q.x, q.y, r[i].z));
    }
    Ok(result)
}

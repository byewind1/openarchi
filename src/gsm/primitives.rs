// Original adapters for GDL drawing primitives, preserving actual symbol coordinates.
impl Vm<'_> {
    fn drawing_primitive(
        &mut self,
        op: &str,
        args: &str,
        kind: &str,
        v: &Values,
        stack: &[DMat4],
        plan: bool,
    ) -> Result<bool, String> {
        let t = *stack.last().ok_or("GDL_TRANSFORM_STACK")?;
        if op == "PROJECT2" {
            if !plan {
                return Err("GDL_PROJECT2_CONTEXT".into());
            }
            let n = self.numeric_arguments(args, v)?;
            if n.len() != 3 || n.iter().any(|x| !x.is_finite() || x.fract() != 0.) {
                return Err("GDL_PROJECT2_ARGUMENTS".into());
            }
            let code = n[0] as i64;
            let method = n[2] as i64;
            if code != 3 {
                return Err("GDL_PROJECT2_UNSUPPORTED_PROJECTION".into());
            }
            if !(0..=2).contains(&method) {
                return Err("GDL_PROJECT2_ARGUMENTS".into());
            }
            // Top view: the 3D body was already derived under the same
            // parameters in the preceding representation pass, so this only
            // projects it and never re-enters 3D evaluation.
            if self.output.triangles_m.is_empty() {
                let warning = "GDL_PROJECT2_NO_3D_GEOMETRY".to_owned();
                if !self.output.warnings.contains(&warning) {
                    self.output.warnings.push(warning);
                }
                return Ok(true);
            }
            let lines = project_top_view(&self.output.triangles_m, method);
            if self.output.plan_lines_m.len() + lines.len() > 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            self.output.plan_lines_m.extend(lines);
            return Ok(true);
        }
        if op == "ARC" || op == "CIRCLE" {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            let n = self.numeric_arguments(args, v)?;
            if n.len() != if op == "ARC" { 3 } else { 1 } || n[0] <= 0. {
                return Err("GDL_3D_ARC_ARGUMENTS".into());
            }
            let (start, end) = if op == "ARC" {
                (n[1], n[2])
            } else {
                (0., 360.)
            };
            let angle = end - start;
            if angle <= 0. || angle > 360. {
                return Err("GDL_3D_ARC_ANGLE".into());
            }
            let steps =
                ((angle / 360. * self.resolution.sides(n[0])? as f64).ceil() as usize).max(1);
            let point = |i: usize| {
                let angle = (start + angle * i as f64 / steps as f64).to_radians();
                DVec3::new(n[0] * angle.cos(), n[0] * angle.sin(), 0.)
            };
            for i in 0..steps {
                if self.model_wire {
                    if self.output.model_lines_m.len() >= 100000 {
                        return Err("GDL_GEOMETRY_BUDGET".into());
                    }
                    self.output.model_lines_m.push([
                        t.transform_point3(point(i)).to_array(),
                        t.transform_point3(point(i + 1)).to_array(),
                    ]);
                } else {
                    self.push_triangle(
                        t,
                        [[0., 0., 0.], point(i).to_array(), point(i + 1).to_array()],
                    )?;
                }
            }
            return Ok(true);
        }
        if op == "HOTSPOT" || op == "HOTSPOT2" {
            if matches!(kind, "Script_1D" | "Script_VL") {
                return Err("GDL_GEOMETRY_IN_PARAMETER_CONTEXT".into());
            }
            let a = arguments(args)?;
            let dim = if op == "HOTSPOT" { 3 } else { 2 };
            if a.len() < dim || a.len() > dim + 5 {
                return Err("GDL_HOTSPOT_ARGUMENTS".into());
            }
            let nums = a
                .iter()
                .take(dim + 4)
                .map(|s| expression(s, v))
                .collect::<Result<Vec<_>, _>>()?;
            if a.len() == dim + 5 {
                value(a[dim + 4], v)?.text()?;
            }
            let p = t.transform_point3(DVec3::new(
                nums[0],
                nums[1],
                if dim == 3 { nums[2] } else { 0. },
            ));
            self.output.hotspots_m.push(p.to_array());
            if self.output.hotspots_m.len() > 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            return Ok(true);
        }
        if op == "LIN_" {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            let n = self.numeric_arguments(args, v)?;
            if n.len() != 6 {
                return Err("GDL_LINE_ARGUMENTS".into());
            }
            if self.output.model_lines_m.len() >= 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            self.output.model_lines_m.push([
                t.transform_point3(DVec3::new(n[0], n[1], n[2])).to_array(),
                t.transform_point3(DVec3::new(n[3], n[4], n[5])).to_array(),
            ]);
            return Ok(true);
        }
        if op == "PLANE" || op == "PLANE_" {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            let n = self.numeric_arguments(args, v)?;
            let stride = if op == "PLANE" { 3 } else { 4 };
            if n.is_empty()
                || n[0] < 3.
                || n[0].fract() != 0.
                || n[0] > 65536.
                || n.len() != 1 + n[0] as usize * stride
            {
                return Err("GDL_PLANE_ARGUMENTS".into());
            }
            let points = n[1..]
                .chunks_exact(stride)
                .map(|p| DVec3::new(p[0], p[1], p[2]))
                .collect::<Vec<_>>();
            self.plane_face(&points, t)?;
            return Ok(true);
        }
        if op == "HOTLINE2" {
            if !plan {
                return Err("GDL_2D_COMMAND_IN_3D".into());
            }
            let n = self.numeric_arguments(args, v)?;
            if n.len() != 4 && n.len() != 5 {
                return Err("GDL_HOTLINE_ARGUMENTS".into());
            }
            if self.output.plan_hotlines_m.len() >= 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            let p = |x, y| {
                let p = t.transform_point3(DVec3::new(x, y, 0.));
                [p.x, p.y]
            };
            self.output
                .plan_hotlines_m
                .push([p(n[0], n[1]), p(n[2], n[3])]);
            return Ok(true);
        }
        if ["POLY2_B", "POLY2_B{2}", "POLY2", "POLY2_"].contains(&op) {
            if !plan || matches!(kind, "Script_1D" | "Script_VL") {
                return Err("GDL_2D_COMMAND_CONTEXT".into());
            }
            let n = self.numeric_arguments(args, v)?;
            let head = if op == "POLY2_B{2}" {
                7
            } else if op == "POLY2_B" {
                4
            } else {
                2
            };
            let stride = if op == "POLY2" { 2 } else { 3 };
            if n.len() < head
                || n[0] < 2.
                || n[0].fract() != 0.
                || n[0] > 65536.
                || n.len() != head + stride * n[0] as usize
            {
                return Err("GDL_POLY2_ARGUMENTS".into());
            }
            let mask = n[1] as i32;
            if n[1].fract() != 0. {
                return Err("GDL_POLY2_MASK".into());
            }
            let records = if stride == 2 {
                n[head..]
                    .chunks_exact(2)
                    .flat_map(|p| [p[0], p[1], 1.])
                    .collect::<Vec<_>>()
            } else {
                n[head..].to_vec()
            };
            for contour in super::polygon::contours(&records, self.resolution)? {
                if mask & 1 != 0 {
                    for (i, pair) in contour.points.windows(2).enumerate() {
                        if contour.flags[i] & 1 == 0 {
                            continue;
                        }
                        let a = t.transform_point3(DVec3::new(pair[0][0], pair[0][1], 0.));
                        let b = t.transform_point3(DVec3::new(pair[1][0], pair[1][1], 0.));
                        self.output.plan_lines_m.push([[a.x, a.y], [b.x, b.y]]);
                    }
                    if (contour.closed || mask & 4 != 0)
                        && contour.points.len() > 2
                        && contour.flags.last().is_some_and(|f| f & 1 != 0)
                    {
                        let a = contour.points[contour.points.len() - 1];
                        let b = contour.points[0];
                        let a = t.transform_point3(DVec3::new(a[0], a[1], 0.));
                        let b = t.transform_point3(DVec3::new(b[0], b[1], 0.));
                        self.output.plan_lines_m.push([[a.x, a.y], [b.x, b.y]]);
                    }
                }
            }
            if mask & 2 != 0 {
                let warning = "GDL_FILL_BINDING_REQUIRED".to_owned();
                if !self.output.warnings.contains(&warning) {
                    self.output.warnings.push(warning);
                }
            }
            if self.output.plan_lines_m.len() > 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            return Ok(true);
        }
        if op == "CIRCLE2" || op == "ARC2" || op == "HOTARC2" {
            if !plan {
                return Err("GDL_2D_COMMAND_IN_3D".into());
            }
            let n = self.numeric_arguments(args, v)?;
            if n.len() != if op == "CIRCLE2" { 3 } else { 5 } && !(op == "HOTARC2" && n.len() == 6)
                || n[2] <= 0.
            {
                return Err("GDL_CIRCLE_ARGUMENTS".into());
            }
            let resolution = self.resolution.sides(n[2])?;
            if self.output.plan_lines_m.len() + self.output.plan_hotlines_m.len() + resolution
                > 100000
            {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            let (a, angle) = if op == "CIRCLE2" {
                (0., 360.)
            } else {
                (n[3], (n[4] - n[3]).rem_euclid(360.))
            };
            let steps = ((angle.abs() / 360. * resolution as f64).ceil() as usize).max(1);
            let p = |degrees: f64| {
                let q = t.transform_point3(DVec3::new(
                    n[0] + n[2] * degrees.to_radians().cos(),
                    n[1] + n[2] * degrees.to_radians().sin(),
                    0.,
                ));
                [q.x, q.y]
            };
            for i in 0..steps {
                let edge = [
                    p(a + angle * i as f64 / steps as f64),
                    p(a + angle * (i + 1) as f64 / steps as f64),
                ];
                if op == "HOTARC2" {
                    self.output.plan_hotlines_m.push(edge);
                } else {
                    self.output.plan_lines_m.push(edge);
                }
            }
            return Ok(true);
        }
        Ok(false)
    }
}

impl Vm<'_> {
    fn plane_face(&mut self, points: &[DVec3], t: DMat4) -> Result<(), String> {
        let origin = points[0];
        let u = (points[1] - origin)
            .try_normalize()
            .ok_or("GDL_DEGENERATE_FACE")?;
        let normal = points
            .iter()
            .skip(2)
            .find_map(|p| u.cross(*p - origin).try_normalize())
            .ok_or("GDL_DEGENERATE_FACE")?;
        let y = normal.cross(u);
        if points
            .iter()
            .any(|p| (*p - origin).dot(normal).abs() > 1e-7)
        {
            return Err("GDL_NONPLANAR_FACE".into());
        }
        let polygon = geo::Polygon::new(
            geo::LineString::from(
                points
                    .iter()
                    .map(|p| {
                        let d = *p - origin;
                        (d.dot(u), d.dot(y))
                    })
                    .collect::<Vec<_>>(),
            ),
            Vec::new(),
        );
        use geo::Validation;
        if !polygon.is_valid() {
            return Err("GDL_INVALID_FACE".into());
        }
        for tri in crate::derived_geometry::triangulate_with_boundary(&polygon) {
            let mut tri = tri.map(|p| (origin + u * p.x + y * p.y).to_array());
            let a = DVec3::from_array(tri[0]);
            if (DVec3::from_array(tri[1]) - a)
                .cross(DVec3::from_array(tri[2]) - a)
                .dot(normal)
                < 0.
            {
                tri.swap(1, 2);
            }
            tri.swap(1, 2);
            self.push_triangle(t, tri)?;
        }
        Ok(())
    }
}

/// Project every 3D triangle onto the XY plane and return de-duplicated plan
/// segments. `method = 0` keeps the raw wireframe; `method = 1` and `2` keep
/// only silhouette/boundary edges (adjacent projected faces with different
/// orientation, or open boundaries), which removes triangulation diagonals and
/// yields a clean architectural plan. Hidden-line visibility beyond this
/// silhouette test is a documented limitation.
fn project_top_view(triangles: &[[[f64; 3]; 3]], method: i64) -> Vec<[[f64; 2]; 2]> {
    use std::collections::BTreeMap;
    fn key(p: [f64; 2]) -> [i64; 2] {
        [
            (p[0] * 1_000_000.).round() as i64,
            (p[1] * 1_000_000.).round() as i64,
        ]
    }
    let mut points: BTreeMap<[i64; 2], [f64; 2]> = BTreeMap::new();
    let mut edges: BTreeMap<([i64; 2], [i64; 2]), (u32, i32, bool)> = BTreeMap::new();
    for triangle in triangles {
        if triangle.iter().flatten().any(|v| !v.is_finite()) {
            continue;
        }
        let p = triangle.map(|q| [q[0], q[1]]);
        let area =
            (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        let sign = if area > 1e-12 {
            1
        } else if area < -1e-12 {
            -1
        } else {
            0
        };
        for (a, b) in [(0usize, 1usize), (1, 2), (2, 0)] {
            let ka = key(p[a]);
            let kb = key(p[b]);
            if ka == kb {
                continue;
            }
            points.entry(ka).or_insert(p[a]);
            points.entry(kb).or_insert(p[b]);
            let edge = if ka < kb { (ka, kb) } else { (kb, ka) };
            let entry = edges.entry(edge).or_insert((0, sign, false));
            entry.0 += 1;
            if entry.0 > 1 && entry.1 != sign {
                entry.2 = true;
            }
        }
    }
    let keep_all = method == 0;
    let mut out = Vec::new();
    for ((ka, kb), (count, _, mixed)) in edges {
        if !keep_all && count == 2 && !mixed {
            continue;
        }
        let (Some(a), Some(b)) = (points.get(&ka).copied(), points.get(&kb).copied()) else {
            continue;
        };
        out.push([a, b]);
    }
    out
}

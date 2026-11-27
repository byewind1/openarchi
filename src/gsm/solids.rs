// Original polygonal solids, reusing OA's boundary-preserving triangulation.
impl Vm<'_> {
    fn numeric_arguments(&mut self, args: &str, v: &Values) -> Result<Vec<f64>, String> {
        let mut out = Vec::new();
        for arg in arguments(args)? {
            let lower = arg.to_ascii_lowercase();
            if (lower.starts_with("get(")
                || lower.starts_with("get (")
                || lower.starts_with("use(")
                || lower.starts_with("use ("))
                && arg.ends_with(')')
            {
                let at = arg.find('(').unwrap();
                let n = expression(&arg[at + 1..arg.len() - 1], v)?;
                if n < 0. || n.fract() != 0. || n as usize > self.buffer.len() {
                    return Err("GDL_BUFFER_UNDERFLOW".into());
                }
                out.extend_from_slice(&self.buffer[..n as usize]);
                if lower.starts_with("get") {
                    self.buffer.drain(..n as usize);
                }
            } else {
                out.push(expression(arg, v)?);
            }
            if out.len() > 65536 {
                return Err("GDL_ARGUMENT_BUDGET".into());
            }
        }
        Ok(out)
    }
    fn push_triangle(&mut self, t: DMat4, tri: [[f64; 3]; 3]) -> Result<(), String> {
        self.push_material_triangle(t, tri, self.current_material)
    }
    fn push_material_triangle(
        &mut self,
        t: DMat4,
        tri: [[f64; 3]; 3],
        material: Option<crate::surfaces::SurfaceId>,
    ) -> Result<(), String> {
        if std::time::Instant::now() >= self.deadline {
            return Err("GDL_TIME_BUDGET".into());
        }
        if self.output.triangles_m.len() >= 100000 {
            return Err("GDL_GEOMETRY_BUDGET".into());
        }
        let mut points = tri.map(|p| t.transform_point3(DVec3::from_array(p)).to_array());
        if t.determinant() < 0. {
            points.swap(1, 2);
        }
        self.output.triangles_m.push(points);
        self.output.triangle_materials.push(material);
        Ok(())
    }
    fn solid_primitive(
        &mut self,
        op: &str,
        args: &str,
        v: &Values,
        t: DMat4,
        plan: bool,
    ) -> Result<bool, String> {
        if ![
            "PRISM", "PRISM_", "CPRISM_", "EXTRUDE", "PYRAMID", "CYLIND", "CONE", "SPHERE",
            "ELLIPS",
        ]
        .contains(&op)
        {
            return Ok(false);
        }
        if plan {
            return Err("GDL_3D_COMMAND_IN_2D".into());
        }
        let n = self.numeric_arguments(args, v)?;
        let saved_material = self.current_material;
        if op == "CPRISM_" && n.len() >= 3 {
            let mut materials = Vec::new();
            for index in &n[..3] {
                materials.push(self.resolve_material(*index)?);
            }
            self.current_material = uniform_material(materials.into_iter())?;
        }
        if ["PRISM", "PRISM_", "CPRISM_", "EXTRUDE", "PYRAMID"].contains(&op) {
            let offset = if op == "CPRISM_" { 3 } else { 0 };
            let head = if op == "EXTRUDE" {
                5
            } else if op == "PYRAMID" {
                3
            } else {
                2
            };
            let stride = if op == "PRISM" { 2 } else { 3 };
            if n.len() < offset + head {
                return Err("GDL_PRISM_ARGUMENTS".into());
            }
            let count = n[offset];
            if count < if stride == 3 { 2. } else { 3. }
                || count.fract() != 0.
                || count > 65536.
                || n.len() != offset + head + stride * count as usize
            {
                return Err("GDL_PRISM_ARGUMENTS".into());
            }
            let records = if stride == 2 {
                n[offset + head..]
                    .chunks_exact(2)
                    .flat_map(|p| [p[0], p[1], 15.])
                    .collect::<Vec<_>>()
            } else {
                n[offset + head..].to_vec()
            };
            let start_triangle = self.output.triangles_m.len();
            let rings = super::polygon::contours(&records, self.resolution)?
                .into_iter()
                .map(|c| c.points)
                .collect::<Vec<_>>();
            if rings.is_empty() || rings.iter().any(|r| r.len() < 3) {
                return Err("GDL_DEGENERATE_POLYGON".into());
            }
            let line = |r: &Vec<[f64; 2]>| {
                geo::LineString::from(r.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>())
            };
            let poly = geo::Polygon::new(line(&rings[0]), rings[1..].iter().map(line).collect());
            use geo::{Area, Validation};
            if poly.unsigned_area() < 1e-12 || !poly.is_valid() {
                return Err("GDL_INVALID_POLYGON".into());
            }
            let delta = if op == "EXTRUDE" {
                DVec3::new(n[1], n[2], n[3])
            } else {
                DVec3::new(0., 0., n[offset + 1])
            };
            if delta.z == 0. || !delta.is_finite() {
                return Err("GDL_NONPOSITIVE_BODY_SIZE".into());
            }
            if op == "PYRAMID" && rings.len() != 1 {
                return Err("GDL_PYRAMID_HOLES".into());
            }
            for mut tri in crate::derived_geometry::triangulate_with_boundary(&poly) {
                let a = tri[1] - tri[0];
                let b = tri[2] - tri[0];
                if a.x * b.y - a.y * b.x < 0. {
                    tri.swap(1, 2);
                }
                let bottom = tri.map(|p| [p.x, p.y, 0.]);
                let mut lower = bottom;
                lower.swap(1, 2);
                self.push_triangle(t, lower)?;
                if op != "PYRAMID" {
                    self.push_triangle(
                        t,
                        bottom.map(|p| (DVec3::from_array(p) + delta).to_array()),
                    )?;
                }
            }
            for (i, ring) in rings.iter().enumerate() {
                let signed = ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .take(ring.len())
                    .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
                    .sum::<f64>();
                let mut r = ring.clone();
                if (signed > 0.) != (i == 0) {
                    r.reverse();
                }
                for (a, b) in r.iter().zip(r.iter().cycle().skip(1)).take(r.len()) {
                    let a = [a[0], a[1], 0.];
                    let b = [b[0], b[1], 0.];
                    if op == "PYRAMID" {
                        self.push_triangle(t, [a, b, [0., 0., delta.z]])?;
                    } else {
                        let c = (DVec3::from_array(b) + delta).to_array();
                        let d = (DVec3::from_array(a) + delta).to_array();
                        self.push_triangle(t, [a, b, c])?;
                        self.push_triangle(t, [a, c, d])?;
                    }
                }
            }
            if delta.z < 0. {
                for tri in &mut self.output.triangles_m[start_triangle..] {
                    tri.swap(1, 2);
                }
            }
            self.current_material = saved_material;
            return Ok(true);
        }
        if op == "CYLIND" || op == "CONE" {
            let needed = if op == "CYLIND" { 2 } else { 5 };
            if n.len() != needed || n[0] <= 0. || n[1] < 0. || n[1] == 0. && op == "CYLIND" {
                return Err("GDL_ROUND_BODY_ARGUMENTS".into());
            }
            let r1 = n[1];
            let r2 = if op == "CYLIND" { r1 } else { n[2] };
            if r2 < 0. || r1 == 0. && r2 == 0. {
                return Err("GDL_ROUND_BODY_ARGUMENTS".into());
            }
            if op == "CONE" && (n[3] != 90. || n[4] != 90.) {
                return Err("GDL_OBLIQUE_CONE_CUT_UNSUPPORTED".into());
            }
            let resolution = self.resolution.sides(r1.max(r2))?;
            for i in 0..resolution {
                let u = i as f64 * std::f64::consts::TAU / resolution as f64;
                let w = ((i + 1) % resolution) as f64 * std::f64::consts::TAU / resolution as f64;
                let a = [r1 * u.cos(), r1 * u.sin(), 0.];
                let b = [r1 * w.cos(), r1 * w.sin(), 0.];
                let c = [r2 * w.cos(), r2 * w.sin(), n[0]];
                let d = [r2 * u.cos(), r2 * u.sin(), n[0]];
                if r1 > 0. {
                    if i > 0 && i + 1 < resolution {
                        self.push_triangle(t, [[r1, 0., 0.], b, a])?;
                    }
                    self.push_triangle(t, [a, b, c])?;
                }
                if r2 > 0. {
                    if i > 0 && i + 1 < resolution {
                        self.push_triangle(t, [[r2, 0., n[0]], d, c])?;
                    }
                    self.push_triangle(t, [a, c, d])?;
                }
            }
            self.current_material = saved_material;
            return Ok(true);
        }
        if op == "SPHERE" || op == "ELLIPS" {
            if n.len() != if op == "ELLIPS" { 2 } else { 1 } || n.iter().any(|n| *n <= 0.) {
                return Err("GDL_SPHERE_ARGUMENTS".into());
            }
            let height = n[0];
            let r = if op == "ELLIPS" { n[1] } else { height };
            let half = op == "ELLIPS";
            let resolution = self.resolution.sides(r.max(height))?;
            let rows = (resolution / 2).max(2);
            if rows * resolution * 2 > 100000 {
                return Err("GDL_GEOMETRY_BUDGET".into());
            }
            let p = |i: usize, j: usize| {
                if j == 0 && !half {
                    return [0., 0., -height];
                }
                if j == rows {
                    return [0., 0., height];
                }
                let u = (i % resolution) as f64 * std::f64::consts::TAU / resolution as f64;
                let v = if half {
                    j as f64 * std::f64::consts::FRAC_PI_2 / rows as f64
                } else {
                    -std::f64::consts::FRAC_PI_2 + j as f64 * std::f64::consts::PI / rows as f64
                };
                [
                    r * v.cos() * u.cos(),
                    r * v.cos() * u.sin(),
                    height * v.sin(),
                ]
            };
            for j in 0..rows {
                for i in 0..resolution {
                    let (a, b, c, d) = (p(i, j), p(i + 1, j), p(i + 1, j + 1), p(i, j + 1));
                    if j > 0 || half {
                        self.push_triangle(t, [a, b, c])?;
                    }
                    if j + 1 < rows {
                        self.push_triangle(t, [a, c, d])?;
                    }
                }
            }
            if half {
                for i in 0..resolution {
                    self.push_triangle(t, [[0., 0., 0.], p(i + 1, 0), p(i, 0)])?;
                }
            }
            self.current_material = saved_material;
            return Ok(true);
        }
        Ok(false)
    }
}

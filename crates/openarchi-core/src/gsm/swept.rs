// Original parametric swept bodies; no imported geometry snapshots.
impl Vm<'_> {
    fn swept_primitive(
        &mut self,
        op: &str,
        args: &str,
        v: &Values,
        t: DMat4,
        plan: bool,
    ) -> Result<bool, String> {
        if op == "ARMC" {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            let p = self.numeric_arguments(args, v)?;
            if p.len() != 6
                || p[1] <= 0.
                || p[0] < p[1] + p[4].abs()
                || p[2] <= 0.
                || p[5] <= 0.
                || p[5] >= 180.
            {
                return Err("GDL_ARMC_ARGUMENTS".into());
            }
            let angle = p[5].to_radians();
            let (sin, cos) = angle.sin_cos();
            if p[0] > p[2] * sin - p[1] * cos {
                return Err("GDL_ARMC_INTERSECTION".into());
            }
            let count = self.resolution.sides(p[1])?;
            let mut start = Vec::new();
            let mut end = Vec::new();
            for i in 0..count {
                let phi = i as f64 * std::f64::consts::TAU / count as f64;
                let y = p[4] + p[1] * phi.sin();
                let x = (p[0] * p[0] - y * y).max(0.).sqrt();
                start.push(DVec3::new(
                    x,
                    y,
                    p[3] + x * cos / sin - p[1] * phi.cos() / sin,
                ));
                end.push(DVec3::new(
                    p[2] * sin + p[1] * phi.cos() * cos,
                    y,
                    p[3] + p[2] * cos - p[1] * phi.cos() * sin,
                ));
            }
            for i in 0..count {
                let j = (i + 1) % count;
                self.surface_quad(t, [start[i], start[j], end[j], end[i]])?;
            }
            // The penetration end is intentionally open against the main tube.
            self.planar_face(t, &end, false)?;
            return Ok(true);
        }
        if op == "TUBE" {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            self.tube_primitive(args, v, t)?;
            return Ok(true);
        }
        if op == "TUBE_" {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            self.tube_underscore_primitive(args, v, t)?;
            return Ok(true);
        }
        if op == "REVOLVE" {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            self.revolved_primitive(args, v, t)?;
            return Ok(true);
        }
        if ["RULED", "RULED{2}"].contains(&op) {
            if plan {
                return Err("GDL_3D_COMMAND_IN_2D".into());
            }
            let n = self.numeric_arguments(args, v)?;
            if n.len() < 2
                || n[0] < 2.
                || n[0] > 16384.
                || n[0].fract() != 0.
                || n[1].fract() != 0.
                || !(0. ..=127.).contains(&n[1])
                || n.len() != 2 + 6 * n[0] as usize
            {
                return Err("GDL_RULED_ARGUMENTS".into());
            }
            let count = n[0] as usize;
            let mask = n[1] as u32;
            let mut base = Vec::new();
            let mut top = Vec::new();
            for i in 0..count {
                let at = 2 + 3 * i;
                if n[at + 2] != 0. && n[at + 2] != 1. {
                    return Err("GDL_RULED_STATUS".into());
                }
                base.push(DVec3::new(n[at], n[at + 1], 0.));
                let at = 2 + 3 * count + 3 * i;
                top.push(DVec3::new(n[at], n[at + 1], n[at + 2]));
            }
            let signed = base
                .iter()
                .zip(base.iter().cycle().skip(1))
                .take(count)
                .map(|(a, b)| a.x * b.y - b.x * a.y)
                .sum::<f64>();
            if op == "RULED{2}" {
                let top_signed = top
                    .iter()
                    .zip(top.iter().cycle().skip(1))
                    .take(count)
                    .map(|(a, b)| a.x * b.y - b.x * a.y)
                    .sum::<f64>();
                if signed * top_signed < 0. {
                    top.reverse();
                }
            }
            let reverse = signed < 0.;
            let start = self.output.triangles_m.len();
            for i in 0..count - 1 {
                self.surface_quad(t, [base[i], base[i + 1], top[i + 1], top[i]])?;
            }
            if mask & 4 != 0 && (base.first() != base.last() || top.first() != top.last()) {
                self.surface_quad(t, [base[count - 1], base[0], top[0], top[count - 1]])?;
            }
            if mask & 1 != 0 {
                self.planar_face(t, &base, true)?;
            }
            if mask & 2 != 0 {
                self.planar_face(t, &top, false)?;
            }
            if reverse {
                for tri in &mut self.output.triangles_m[start..] {
                    tri.swap(1, 2);
                }
            }
            return Ok(true);
        }
        if op != "ELBOW" {
            return Ok(false);
        }
        if plan {
            return Err("GDL_3D_COMMAND_IN_2D".into());
        }
        let n = self.numeric_arguments(args, v)?;
        if n.len() != 3 || n[2] <= 0. || n[0] <= n[2] || n[1] <= 0. || n[1] > 360. {
            return Err("GDL_ELBOW_ARGUMENTS".into());
        }
        let (radius, angle, tube) = (n[0], n[1].to_radians(), n[2]);
        let circle = self.resolution.sides(tube)?;
        let turn =
            ((n[1] / 360. * self.resolution.sides(radius + tube)? as f64).ceil() as usize).max(1);
        let full = n[1] == 360.;
        if circle * turn * 2 + circle * 2 > 100000 {
            return Err("GDL_GEOMETRY_BUDGET".into());
        }
        // The initial cross section is centered at the local origin. Its
        // tangent is +Z; its center follows the XZ arc centered at (r,0,0).
        let point = |i: usize, j: usize| {
            let phi = (i % circle) as f64 * std::f64::consts::TAU / circle as f64;
            let theta = if full && j == turn {
                0.
            } else {
                angle * j as f64 / turn as f64
            };
            let radial = radius - tube * phi.cos();
            [
                radius - radial * theta.cos(),
                tube * phi.sin(),
                radial * theta.sin(),
            ]
        };
        for i in 0..circle {
            for j in 0..turn {
                let a = point(i, j);
                let b = point(i + 1, j);
                let c = point(i + 1, j + 1);
                let d = point(i, j + 1);
                self.push_triangle(t, [a, b, c])?;
                self.push_triangle(t, [a, c, d])?;
            }
        }
        if !full {
            for i in 1..circle - 1 {
                self.push_triangle(t, [point(0, 0), point(i + 1, 0), point(i, 0)])?;
                self.push_triangle(t, [point(0, turn), point(i, turn), point(i + 1, turn)])?;
            }
        }
        Ok(true)
    }

    fn surface_quad(&mut self, t: DMat4, p: [DVec3; 4]) -> Result<(), String> {
        for tri in [[p[0], p[1], p[2]], [p[0], p[2], p[3]]] {
            if (tri[1] - tri[0]).cross(tri[2] - tri[0]).length_squared() > 1e-24 {
                self.push_triangle(t, tri.map(|p| p.to_array()))?;
            }
        }
        Ok(())
    }

    // Degenerate caps have no surface; non-planar RULED tops are omitted by
    // the command's documented semantics. Concave planar caps keep their edges.
    fn planar_face(&mut self, t: DMat4, points: &[DVec3], reverse: bool) -> Result<(), String> {
        let Some(&origin) = points.first() else {
            return Ok(());
        };
        let normal = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .take(points.len())
            .fold(DVec3::ZERO, |n, (a, b)| n + a.cross(*b));
        let Some(normal) = normal.try_normalize() else {
            return Ok(());
        };
        if points.iter().any(|p| normal.dot(*p - origin).abs() > 1e-8) {
            return Ok(());
        }
        let Some(u) = points.iter().find_map(|p| (*p - origin).try_normalize()) else {
            return Ok(());
        };
        let v = normal.cross(u);
        let contour = geo::LineString::from(
            points
                .iter()
                .map(|p| {
                    let d = *p - origin;
                    (u.dot(d), v.dot(d))
                })
                .collect::<Vec<_>>(),
        );
        let polygon = geo::Polygon::new(contour, Vec::new());
        use geo::{Area, Validation};
        if polygon.unsigned_area() < 1e-12 {
            return Ok(());
        }
        if !polygon.is_valid() {
            return Err("GDL_INVALID_CAP_POLYGON".into());
        }
        for tri in crate::derived_geometry::triangulate_with_boundary(&polygon) {
            let mut tri = tri.map(|p| (origin + u * p.x + v * p.y).to_array());
            let q = tri.map(DVec3::from_array);
            if (q[1] - q[0]).cross(q[2] - q[0]).dot(normal) < 0. {
                tri.swap(1, 2);
            }
            if reverse {
                tri.swap(1, 2);
            }
            self.push_triangle(t, tri)?;
        }
        Ok(())
    }
}

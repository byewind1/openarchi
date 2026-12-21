// A bent prism uses tangent planes, unlike the inscribed faceting of ELBOW.
// Split source cap triangles and boundary edges at the actual angular seams;
// holes and concavity retain the original polygon topology.
impl Vm<'_> {
    fn bent_prism(&mut self, args: &str, v: &Values, t: DMat4) -> Result<(), String> {
        let n = self.numeric_arguments(args, v)?;
        if n.len() < 6
            || n[3] < 3.
            || n[3] > 16384.
            || n[3].fract() != 0.
            || n.len() != 6 + 3 * n[3] as usize
            || n[5] <= 0.
            || n[5] + n[4] <= 0.
            || n[4] == 0.
        {
            return Err("GDL_BPRISM_ARGUMENTS".into());
        }
        let saved_material = self.current_material;
        let mut materials = Vec::new();
        for index in &n[..3] {
            materials.push(self.resolve_material(*index)?);
        }
        self.current_material = uniform_material(materials.into_iter())?;
        let height = n[4];
        let radius = n[5];
        let rings = super::polygon::contours(&n[6..], self.resolution)?
            .into_iter()
            .map(|c| {
                c.points
                    .into_iter()
                    .map(|p| DVec3::new(p[0], p[1], 0.))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let polygon = profile_polygon(&rings)?;
        let count = self.resolution.sides(radius.max(radius + height))?;
        let step = std::f64::consts::TAU / count as f64;
        let lo = rings
            .iter()
            .flatten()
            .map(|p| p.x)
            .fold(f64::INFINITY, f64::min);
        let hi = rings
            .iter()
            .flatten()
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        if (hi - lo) / radius > std::f64::consts::TAU + 1e-10 {
            return Err("GDL_BPRISM_MULTIPLE_WRAP_UNVERIFIED".into());
        }
        let mut seams = vec![lo];
        let first = (lo / radius / step - 0.5).floor() as i64 + 1;
        let last = (hi / radius / step - 0.5).ceil() as i64;
        if last - first > 2048 {
            return Err("GDL_GEOMETRY_BUDGET".into());
        }
        for i in first..last {
            let x = radius * (i as f64 + 0.5) * step;
            if x > lo + 1e-12 && x < hi - 1e-12 {
                seams.push(x);
            }
        }
        seams.push(hi);
        let map = |p: DVec3, z: f64| {
            let angle = p.x / radius;
            let nearest = (angle / step).round() * step;
            let r = (radius + z) / (angle - nearest).cos();
            DVec3::new(r * angle.sin(), p.y, r * angle.cos() - radius)
        };
        let start = self.output.triangles_m.len();
        for tri in crate::derived_geometry::triangulate_with_boundary(&polygon) {
            let mut points = tri.map(|p| DVec3::new(p.x, p.y, 0.));
            if (points[1] - points[0]).cross(points[2] - points[0]).z < 0. {
                points.swap(1, 2);
            }
            for seam in seams.windows(2) {
                let (part, _) = partition_surface_polygon(&points, DVec3::X, seam[0]);
                let (part, _) = partition_surface_polygon(&part, -DVec3::X, -seam[1]);
                for i in 1..part.len().saturating_sub(1) {
                    let p = [part[0], part[i], part[i + 1]];
                    let mut bottom = p.map(|p| map(p, 0.).to_array());
                    bottom.swap(1, 2);
                    let top = p.map(|p| map(p, height).to_array());
                    if (DVec3::from_array(bottom[1]) - DVec3::from_array(bottom[0]))
                        .cross(DVec3::from_array(bottom[2]) - DVec3::from_array(bottom[0]))
                        .length_squared()
                        > 1e-24
                    {
                        self.push_triangle(t, bottom)?;
                        self.push_triangle(t, top)?;
                    }
                }
            }
        }
        for (index, ring) in rings.iter().enumerate() {
            let mut ring = ring.clone();
            if (profile_area(&ring) > 0.) != (index == 0) {
                ring.reverse();
            }
            for (a, b) in ring
                .iter()
                .zip(ring.iter().cycle().skip(1))
                .take(ring.len())
            {
                let delta = *b - *a;
                let mut positions = vec![0., 1.];
                if delta.x.abs() > 1e-14 {
                    positions.extend(
                        seams
                            .iter()
                            .map(|x| (*x - a.x) / delta.x)
                            .filter(|s| *s > 1e-12 && *s < 1. - 1e-12),
                    );
                    positions.sort_by(f64::total_cmp);
                    positions.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
                }
                for span in positions.windows(2) {
                    let a = *a + delta * span[0];
                    let b = a + delta * (span[1] - span[0]);
                    self.surface_quad(t, [map(a, 0.), map(b, 0.), map(b, height), map(a, height)])?;
                }
            }
        }
        if height < 0. {
            for tri in &mut self.output.triangles_m[start..] {
                tri.swap(1, 2);
            }
        }
        let warning = "GDL_BPRISM_ATTRIBUTES_BINDING_REQUIRED".to_owned();
        if !self.output.warnings.contains(&warning) {
            self.output.warnings.push(warning);
        }
        self.current_material = saved_material;
        Ok(())
    }
}

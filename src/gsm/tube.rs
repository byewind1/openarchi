// Original TUBE joint sections: bisector-plane mitering preserves section size
// along the adjacent segments; endpoint direction helpers are never body nodes.
impl Vm<'_> {
    fn tube_primitive(&mut self, args: &str, v: &Values, t: DMat4) -> Result<(), String> {
        let n = self.numeric_arguments(args, v)?;
        if n.len() < 3
            || n[0] < 2.
            || n[1] < 4.
            || n[0] > 16384.
            || n[1] > 16384.
            || n[..3].iter().any(|x| x.fract() != 0.)
            || !(0. ..=8191.).contains(&n[2])
            || n.len() != 3 + 3 * n[0] as usize + 4 * n[1] as usize
        {
            return Err("GDL_TUBE_ARGUMENTS".into());
        }
        let count = n[0] as usize;
        let path_count = n[1] as usize;
        let contours = super::polygon::contours(&n[3..3 + count * 3], self.resolution)?;
        if contours.len() != 1 || contours[0].points.len() < 3 {
            return Err("GDL_TUBE_PROFILE".into());
        }
        let profile = &contours[0].points;
        if profile.len() * (path_count - 3) * 2 > 100000 {
            return Err("GDL_GEOMETRY_BUDGET".into());
        }
        let path = n[3 + count * 3..]
            .chunks_exact(4)
            .map(|p| (DVec3::new(p[0], p[1], p[2]), p[3].to_radians()))
            .collect::<Vec<_>>();
        let mut sections = Vec::new();
        let mut previous_w = DVec3::Y;
        for i in 1..path_count - 1 {
            let incoming = (path[i].0 - path[i - 1].0)
                .try_normalize()
                .ok_or("GDL_TUBE_ZERO_SEGMENT")?;
            let outgoing = (path[i + 1].0 - path[i].0)
                .try_normalize()
                .ok_or("GDL_TUBE_ZERO_SEGMENT")?;
            let tangent = (incoming + outgoing)
                .try_normalize()
                .ok_or("GDL_TUBE_REVERSED_SEGMENT")?;
            let upward = DVec3::Z - tangent * tangent.z;
            let w = if upward.length_squared() > 1e-20 {
                upward.normalize()
            } else {
                (previous_w - tangent * previous_w.dot(tangent))
                    .try_normalize()
                    .unwrap_or(DVec3::Y)
            };
            let u = w.cross(tangent).normalize();
            previous_w = w;
            let bend = (outgoing - incoming).try_normalize();
            let cosine = tangent.dot(incoming);
            if cosine < 1e-8 {
                return Err("GDL_TUBE_MITER_LIMIT".into());
            }
            let (sin, cos) = path[i].1.sin_cos();
            let points = profile
                .iter()
                .map(|p| {
                    let q = u * (p[0] * cos - p[1] * sin) + w * (p[0] * sin + p[1] * cos);
                    let q = if let Some(b) = bend {
                        q + b * q.dot(b) * (1. / cosine - 1.)
                    } else {
                        q
                    };
                    path[i].0 + q
                })
                .collect::<Vec<_>>();
            sections.push(points);
        }
        let start = self.output.triangles_m.len();
        for section in sections.windows(2) {
            for i in 0..profile.len() {
                let next = (i + 1) % profile.len();
                self.surface_quad(
                    t,
                    [
                        section[0][i],
                        section[0][next],
                        section[1][next],
                        section[1][i],
                    ],
                )?;
            }
        }
        let mask = n[2] as u32;
        if mask & 1 != 0 {
            self.planar_face(t, &sections[0], true)?;
        }
        if mask & 2 != 0 {
            self.planar_face(t, sections.last().unwrap(), false)?;
        }
        let signed = profile
            .iter()
            .zip(profile.iter().cycle().skip(1))
            .take(profile.len())
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum::<f64>();
        if signed < 0. {
            for tri in &mut self.output.triangles_m[start..] {
                tri.swap(1, 2);
            }
        }
        Ok(())
    }
}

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

// Archicad `TUBE_` signature: pathPoints, sectionPoints, mask, then path
// (x,y,z) triples followed by section (u,v) pairs. Unlike `TUBE`, every path
// point is a body node (no endpoint direction-helper nodes), matching the
// spiral-handrail script in the OpenBrep HSF sample.
impl Vm<'_> {
    fn tube_underscore_primitive(
        &mut self,
        args: &str,
        v: &Values,
        t: DMat4,
    ) -> Result<(), String> {
        let n = self.numeric_arguments(args, v)?;
        if n.len() < 3 {
            return Err("GDL_TUBE_ARGUMENTS".into());
        }
        let (path_count, section_count, mask) = (n[0], n[1], n[2]);
        if path_count < 2.
            || section_count < 3.
            || path_count > 16384.
            || section_count > 16384.
            || path_count.fract() != 0.
            || section_count.fract() != 0.
            || !(0. ..=8191.).contains(&mask)
        {
            return Err("GDL_TUBE_ARGUMENTS".into());
        }
        let pc = path_count as usize;
        let sc = section_count as usize;
        if n.len() != 3 + 3 * pc + 2 * sc {
            return Err("GDL_TUBE_ARGUMENTS".into());
        }
        let path = n[3..3 + 3 * pc]
            .chunks_exact(3)
            .map(|p| DVec3::new(p[0], p[1], p[2]))
            .collect::<Vec<_>>();
        let section = n[3 + 3 * pc..]
            .chunks_exact(2)
            .map(|p| [p[0], p[1]])
            .collect::<Vec<_>>();
        if path.iter().any(|p| !p.is_finite()) || section.iter().flatten().any(|x| !x.is_finite()) {
            return Err("GDL_TUBE_PROFILE".into());
        }
        let signed = section
            .iter()
            .zip(section.iter().cycle().skip(1))
            .take(sc)
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum::<f64>();
        if signed.abs() < 1e-12 {
            return Err("GDL_TUBE_PROFILE".into());
        }
        if sc * pc * 2 + sc * 2 > 100000 {
            return Err("GDL_GEOMETRY_BUDGET".into());
        }
        let tangent = |i: usize| -> Result<DVec3, String> {
            let delta = if i == 0 {
                path[1] - path[0]
            } else if i + 1 == pc {
                path[i] - path[i - 1]
            } else {
                path[i + 1] - path[i - 1]
            };
            delta
                .try_normalize()
                .ok_or_else(|| "GDL_TUBE_ZERO_SEGMENT".to_string())
        };
        let mut rings: Vec<Vec<DVec3>> = Vec::with_capacity(pc);
        let mut previous_w = DVec3::ZERO;
        for i in 0..pc {
            let direction = tangent(i)?;
            let w = if i == 0 {
                stable_perp(direction)
            } else {
                (previous_w - direction * previous_w.dot(direction))
                    .try_normalize()
                    .unwrap_or_else(|| stable_perp(direction))
            };
            let u = w.cross(direction).normalize();
            previous_w = w;
            rings.push(
                section
                    .iter()
                    .map(|p| path[i] + u * p[0] + w * p[1])
                    .collect(),
            );
        }
        let start = self.output.triangles_m.len();
        for pair in rings.windows(2) {
            for i in 0..sc {
                let next = (i + 1) % sc;
                self.surface_quad(t, [pair[0][i], pair[0][next], pair[1][next], pair[1][i]])?;
            }
        }
        let mask = mask as u32;
        if mask & 1 != 0 {
            self.planar_face(t, &rings[0], true)?;
        }
        if mask & 2 != 0 {
            self.planar_face(t, rings.last().unwrap(), false)?;
        }
        if signed < 0. {
            for tri in &mut self.output.triangles_m[start..] {
                tri.swap(1, 2);
            }
        }
        Ok(())
    }
}

fn stable_perp(direction: DVec3) -> DVec3 {
    let hint = if direction.z.abs() < 0.9 {
        DVec3::Z
    } else {
        DVec3::X
    };
    (hint - direction * hint.dot(direction))
        .try_normalize()
        .unwrap_or(DVec3::Y)
}

// Original revolution of an XY profile about its X axis, with explicit caps.
impl Vm<'_> {
    fn revolved_primitive(&mut self, args: &str, v: &Values, t: DMat4) -> Result<(), String> {
        let n = self.numeric_arguments(args, v)?;
        if n.len() < 3
            || n[0] < 2.
            || n[0] > 16384.
            || n[0].fract() != 0.
            || n.len() != 3 + 3 * n[0] as usize
            || n[1] <= 0.
            || n[1] > 360.
            || n[2].fract() != 0.
            || !(0. ..=511.).contains(&n[2])
        {
            return Err("GDL_REVOLVE_ARGUMENTS".into());
        }
        let contours = super::polygon::contours(&n[3..], self.resolution)?;
        if contours.len() != 1 {
            return Err("GDL_REVOLVE_PROFILE_HOLES".into());
        }
        let contour = &contours[0];
        let mut profile = contour.points.clone();
        if profile.len() < 2 || profile.iter().any(|p| p[1] < 0.) {
            return Err("GDL_REVOLVE_PROFILE".into());
        }
        if contour.closed {
            profile.push(profile[0]);
        }
        if profile.windows(2).any(|p| p[0][1] == 0. && p[1][1] == 0.) {
            return Err("GDL_REVOLVE_AXIS_EDGE".into());
        }
        let radius = profile.iter().map(|p| p[1]).fold(0., f64::max);
        let steps = ((n[1] / 360. * self.resolution.sides(radius)? as f64).ceil() as usize).max(1);
        if steps * profile.len() * 2 > 100000 {
            return Err("GDL_GEOMETRY_BUDGET".into());
        }
        let full = n[1] == 360.;
        let mask = n[2] as u32;
        let angle = n[1].to_radians();
        let point = |p: [f64; 2], j: usize| {
            let a = if full && j == steps {
                0.
            } else {
                angle * j as f64 / steps as f64
            };
            DVec3::new(p[0], p[1] * a.cos(), p[1] * a.sin())
        };
        let mut section = profile.clone();
        if !contour.closed {
            section.extend([[profile.last().unwrap()[0], 0.], [profile[0][0], 0.]]);
        }
        let signed = section
            .iter()
            .zip(section.iter().cycle().skip(1))
            .take(section.len())
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum::<f64>();
        let start = self.output.triangles_m.len();
        for edge in profile.windows(2) {
            for j in 0..steps {
                self.surface_quad(
                    t,
                    [
                        point(edge[0], j),
                        point(edge[0], j + 1),
                        point(edge[1], j + 1),
                        point(edge[1], j),
                    ],
                )?;
            }
        }
        if !contour.closed {
            for (p, bit, reverse) in [(profile[0], 1, true), (*profile.last().unwrap(), 2, false)] {
                if mask & bit != 0 && p[1] > 0. {
                    let mut cap = (0..=steps).map(|j| point(p, j)).collect::<Vec<_>>();
                    if !full {
                        cap.push(DVec3::new(p[0], 0., 0.));
                    }
                    self.planar_face(t, &cap, reverse)?;
                }
            }
        }
        if !full {
            if mask & 4 != 0 {
                self.planar_face(
                    t,
                    &section.iter().map(|p| point(*p, 0)).collect::<Vec<_>>(),
                    false,
                )?;
            }
            if mask & 8 != 0 {
                self.planar_face(
                    t,
                    &section.iter().map(|p| point(*p, steps)).collect::<Vec<_>>(),
                    true,
                )?;
            }
        }
        if signed > 0. {
            for tri in &mut self.output.triangles_m[start..] {
                tri.swap(1, 2);
            }
        }
        Ok(())
    }
}

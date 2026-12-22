//! Original decoding of explicit GDL polygon records, including circular arcs.
#[derive(Clone, Debug)]
pub(super) struct Contour {
    pub points: Vec<[f64; 2]>,
    pub flags: Vec<i32>,
    pub closed: bool,
}
pub(super) fn contours(
    records: &[f64],
    resolution: super::tessellation::Resolution,
) -> Result<Vec<Contour>, String> {
    if records.len() % 3 != 0 {
        return Err("GDL_POLYGON_ARGUMENTS".into());
    }
    let mut result = Vec::new();
    let mut points = Vec::<[f64; 2]>::new();
    let mut flags = Vec::new();
    let mut center = None;
    let mut tangent: Option<glam::DVec2> = None;
    fn finish(
        out: &mut Vec<Contour>,
        points: &mut Vec<[f64; 2]>,
        flags: &mut Vec<i32>,
        closed: bool,
    ) {
        if points.is_empty() {
            return;
        }
        let same = points.len() > 1 && points.first() == points.last();
        if same {
            points.pop();
            flags.pop();
        }
        out.push(Contour {
            points: std::mem::take(points),
            flags: std::mem::take(flags),
            closed: closed || same,
        });
    }
    for r in records.chunks_exact(3) {
        let (x, y, s) = (r[0], r[1], r[2]);
        if !x.is_finite() || !y.is_finite() || s.fract() != 0. {
            return Err("GDL_POLYGON_RECORD".into());
        }
        let s = s as i32;
        if s == -1 {
            finish(&mut result, &mut points, &mut flags, true);
            tangent = None;
            continue;
        }
        if s == 600 {
            finish(&mut result, &mut points, &mut flags, false);
            points.push([x, y]);
            flags.push(0);
            tangent = None;
            continue;
        }
        if s == 700 {
            finish(&mut result, &mut points, &mut flags, true);
            tangent = None;
            continue;
        }
        if s == 800 {
            tangent = Some(
                glam::DVec2::new(x, y)
                    .try_normalize()
                    .ok_or("GDL_POLYGON_ZERO_TANGENT")?,
            );
            continue;
        }
        if (900..1000).contains(&s) {
            if points.len() > 2 && points.first() == points.last() {
                finish(&mut result, &mut points, &mut flags, true);
            }
            center = Some([x, y]);
            continue;
        }
        if (1000..1100).contains(&s) || (2000..2100).contains(&s) || (3000..3100).contains(&s) {
            let p = glam::DVec2::from_array(*points.last().ok_or("GDL_ARC_START_MISSING")?);
            let (c, angle, end) = if s < 2000 {
                let t = tangent.ok_or("GDL_ARC_TANGENT_MISSING")?;
                let target = glam::DVec2::new(x, y);
                let d = target - p;
                let normal = glam::DVec2::new(-t.y, t.x);
                let denominator = 2. * d.dot(normal);
                if denominator.abs() < 1e-14 {
                    return Err("GDL_TANGENTIAL_ARC_DEGENERATE".into());
                }
                let radius = d.length_squared() / denominator;
                let c = p + normal * radius;
                let a = p - c;
                let b = target - c;
                let angle = (a.x * b.y - a.y * b.x).atan2(a.dot(b));
                let angle = if radius > 0. {
                    angle.rem_euclid(std::f64::consts::TAU)
                } else {
                    -(-angle).rem_euclid(std::f64::consts::TAU)
                };
                (c, angle, Some(target))
            } else if s < 3000 {
                if x <= 0. || y == 0. || y.abs() > 360. {
                    return Err("GDL_ARC_RADIUS_OR_ANGLE".into());
                }
                let t = tangent.ok_or("GDL_ARC_TANGENT_MISSING")?;
                (
                    p + glam::DVec2::new(-t.y, t.x) * x * y.signum(),
                    y.to_radians(),
                    None,
                )
            } else {
                let c = glam::DVec2::from_array(center.ok_or("GDL_ARC_CENTER_MISSING")?);
                let a = p - c;
                let b = glam::DVec2::new(x, y) - c;
                if b.length_squared() < 1e-24 {
                    return Err("GDL_ARC_END_RADIUS".into());
                }
                // A radius endpoint selects the minor arc in either direction,
                // as in OpenBrep's status-record expansion. A specified major
                // sweep belongs to 4000 + status, with an explicit angle.
                let cross = a.x * b.y - a.y * b.x;
                let angle = if cross == 0. && a.dot(b) < 0. {
                    std::f64::consts::PI
                } else {
                    cross.atan2(a.dot(b))
                };
                (c, angle, None)
            };
            let radius = (p - c).length();
            if radius <= 0. || angle.abs() < 1e-14 {
                return Err("GDL_ARC_RADIUS_OR_ANGLE".into());
            }
            let steps = ((angle.abs() / std::f64::consts::TAU * resolution.sides(radius)? as f64)
                .ceil() as usize)
                .max(1);
            if points.len() + steps > 65536 {
                return Err("GDL_POLYGON_BUDGET".into());
            }
            let start = (p.y - c.y).atan2(p.x - c.x);
            for i in 1..=steps {
                let a = start + angle * i as f64 / steps as f64;
                let q = if i == steps {
                    end.unwrap_or(c + glam::DVec2::new(a.cos(), a.sin()) * radius)
                } else {
                    c + glam::DVec2::new(a.cos(), a.sin()) * radius
                };
                points.push(q.to_array());
                flags.push(s % 100);
            }
            let radius = glam::DVec2::from_array(*points.last().unwrap()) - c;
            tangent = Some(glam::DVec2::new(-radius.y, radius.x).normalize() * angle.signum());
            continue;
        }
        if (4000..4100).contains(&s) {
            let c = center.ok_or("GDL_ARC_CENTER_MISSING")?;
            if y.abs() > 360. || y == 0. {
                return Err("GDL_ARC_ANGLE".into());
            }
            if points.len() > 2 && points.first() == points.last() {
                finish(&mut result, &mut points, &mut flags, true);
            }
            let start = points.last().copied().unwrap_or([c[0] + x, c[1]]);
            let radius = (start[0] - c[0]).hypot(start[1] - c[1]);
            if radius <= 0. {
                return Err("GDL_ARC_RADIUS".into());
            }
            if points.is_empty() {
                points.push(start);
                flags.push(s % 100);
            }
            let angle = (start[1] - c[1]).atan2(start[0] - c[0]);
            let steps =
                ((y.abs() / 360. * resolution.sides(radius)? as f64).ceil() as usize).max(1);
            if points.len() + steps > 65536 {
                return Err("GDL_POLYGON_BUDGET".into());
            }
            for i in 1..=steps {
                let a = angle + y.to_radians() * i as f64 / steps as f64;
                let point = if i == steps && (y.abs() - 360.).abs() < 1e-10 {
                    start
                } else {
                    [c[0] + radius * a.cos(), c[1] + radius * a.sin()]
                };
                points.push(point);
                flags.push(s % 100);
            }
            let radius =
                glam::DVec2::from_array(*points.last().unwrap()) - glam::DVec2::from_array(c);
            tangent = Some(glam::DVec2::new(-radius.y, radius.x).normalize() * y.signum());
            continue;
        }
        let (point, flag) = if (0..100).contains(&s) {
            ([x, y], s)
        } else if (100..200).contains(&s) {
            let p = points.last().ok_or("GDL_POLYGON_START_MISSING")?;
            ([p[0] + x, p[1] + y], s % 100)
        } else if (200..300).contains(&s) {
            let p = points.last().ok_or("GDL_POLYGON_START_MISSING")?;
            (
                [
                    p[0] + x * y.to_radians().cos(),
                    p[1] + x * y.to_radians().sin(),
                ],
                s % 100,
            )
        } else if (300..400).contains(&s) {
            let p = glam::DVec2::from_array(*points.last().ok_or("GDL_POLYGON_START_MISSING")?);
            (
                (p + tangent.ok_or("GDL_POLYGON_TANGENT_MISSING")? * x).to_array(),
                s % 100,
            )
        } else {
            return Err(format!("GDL_POLYGON_STATUS_UNSUPPORTED: {s}"));
        };
        if let Some(previous) = points.last() {
            if let Some(t) = (glam::DVec2::from_array(point) - glam::DVec2::from_array(*previous))
                .try_normalize()
            {
                tangent = Some(t);
            }
        }
        points.push(point);
        flags.push(flag);
    }
    finish(&mut result, &mut points, &mut flags, false);
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn circles_and_holes_use_centers_radii_and_angles() {
        let p = contours(
            &[0., 0., 901., 2., 360., 4001., 0., 0., 901., 1., 360., 4001.],
            super::super::tessellation::Resolution::Sides(36),
        )
        .unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].points.len(), 36);
        assert_eq!(p[0].points[0], [2., 0.]);
        assert_eq!(p[1].points[0], [1., 0.]);
        assert!(p.iter().all(|r| r.closed));
        assert!(
            contours(
                &[0., 0., 900., 2., 0., 4001.],
                super::super::tessellation::Resolution::Sides(36)
            )
            .is_err()
        );
    }
}

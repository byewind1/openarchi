//! Per-radius curve subdivision. Runtime directives are local to a script call.
#[derive(Clone, Copy, Debug)]
pub(super) enum Resolution {
    Sides(usize),
    Tolerance(f64),
    Radius { minimum: f64, maximum: f64 },
}
impl Default for Resolution {
    fn default() -> Self {
        Self::Sides(36)
    }
}
impl Resolution {
    pub(super) fn sides(self, radius: f64) -> Result<usize, String> {
        if !radius.is_finite() || radius <= 0. {
            return Err("GDL_ARC_RADIUS".into());
        }
        let count = match self {
            Self::Sides(n) => n as f64,
            Self::Tolerance(error) => {
                // r*(1-cos(pi/n)) < error. Reject an excessive request rather
                // than silently violate its geometric tolerance at a budget cap.
                let angle = (1. - error / radius).clamp(-1., 1.).acos();
                (std::f64::consts::PI / angle).floor() + 1.
            }
            Self::Radius { minimum, maximum } => {
                if radius < minimum {
                    6.
                } else if radius >= maximum {
                    36.
                } else {
                    (6. + 30. * (radius - minimum) / (maximum - minimum)).round()
                }
            }
        };
        if !count.is_finite() || count > 2048. {
            return Err("GDL_RESOLUTION_LIMIT".into());
        }
        Ok((count as usize).max(3))
    }
}

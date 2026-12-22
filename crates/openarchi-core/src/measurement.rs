//! Transient, read-only world-coordinate measurements. UI adapters decide input
//! ownership; this service has no Editor, filesystem, camera or screen lengths.
//! Angle presentation and input-plane policies belong to the observed adapter
//! contract, not to these mathematical quantities.
use glam::DVec3;

/// AC29's measured 3D polar pair is horizontal projection / height, with
/// distance and inclination in that vertical plane. Keep the XY direction
/// from the actual point; at a coincident reference the observed default is +X.
pub fn slope_plane_offset(raw: DVec3, projection_m: f64, height_m: f64) -> DVec3 {
    let horizontal = raw.x.hypot(raw.y);
    let direction = if horizontal > 0. {
        raw.truncate() / horizontal
    } else {
        glam::DVec2::X
    };
    DVec3::new(
        direction.x * projection_m,
        direction.y * projection_m,
        height_m,
    )
}

/// Measured without an active angular guide: plan direction or model
/// inclination. Both displays observed unsigned angles; input remains signed.
pub fn measured_angle_deg(space: MeasurementSpace, delta: DVec3) -> f64 {
    match space {
        MeasurementSpace::Plan => delta.y.atan2(delta.x).to_degrees().abs(),
        MeasurementSpace::Model => delta.z.atan2(delta.x.hypot(delta.y)).to_degrees().abs(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasurementSpace {
    Plan,
    Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasurementError {
    Inactive,
    InvalidPoint,
    NonFiniteResult,
    ContextChanged,
    AllocationFailed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasurementReading {
    pub delta_m: DVec3,
    pub distance_m: f64,
    /// A mathematical XY projection, not a claim about an unverified UI field.
    pub xy_projection_m: f64,
    /// Accepted segments plus the current live segment; no implicit closing edge.
    pub cumulative_m: f64,
    /// Absolute algebraic area of the temporarily closed XY path, Plan only.
    /// Self-intersection presentation is deliberately left to the adapter contract.
    pub algebraic_plan_area_m2: Option<f64>,
    pub position_m: DVec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MeasurementAction {
    Begin(MeasurementSpace),
    Move(Option<DVec3>),
    Accept(DVec3),
    /// Explicit primitive; Escape/backtracking mappings require their own evidence.
    Clear,
    Finish,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeasurementSession {
    binding: Option<(u64, u64)>,
    space: Option<MeasurementSpace>,
    accepted: Vec<DVec3>,
    cursor: Option<DVec3>,
    accepted_length_m: f64,
}

impl MeasurementSession {
    pub fn active(&self) -> bool {
        self.space.is_some()
    }
    pub fn space(&self) -> Option<MeasurementSpace> {
        self.space
    }
    pub fn points(&self) -> &[DVec3] {
        &self.accepted
    }
    pub fn cursor(&self) -> Option<DVec3> {
        self.cursor
    }
    /// Called with the actual document identity, never with an untrusted request.
    /// Navigation does not change this binding; a different document/revision does.
    pub fn synchronize(&mut self, session: u64, revision: u64) {
        let binding = (session, revision);
        if self.binding.is_some_and(|old| old != binding) {
            *self = Self::default();
        }
        self.binding = Some(binding);
    }
    pub fn apply(&mut self, action: MeasurementAction) -> Result<(), MeasurementError> {
        match action {
            MeasurementAction::Begin(space) => {
                self.space = Some(space);
                self.clear_points();
            }
            MeasurementAction::Finish => {
                self.space = None;
                self.clear_points();
            }
            MeasurementAction::Clear => {
                self.require_active()?;
                self.clear_points();
            }
            MeasurementAction::Move(point) => {
                self.require_active()?;
                if let Some(point) = point {
                    self.validate_point(point)?;
                    self.read_at(Some(point))?;
                }
                self.cursor = point;
            }
            MeasurementAction::Accept(point) => {
                self.require_active()?;
                self.validate_point(point)?;
                let reading = self.read_at(Some(point))?;
                self.accepted
                    .try_reserve(1)
                    .map_err(|_| MeasurementError::AllocationFailed)?;
                self.accepted.push(point);
                self.accepted_length_m = reading.map_or(0., |r| r.cumulative_m);
                self.cursor = Some(point);
            }
        }
        Ok(())
    }
    pub fn reading(&self) -> Result<Option<MeasurementReading>, MeasurementError> {
        self.read_at(self.cursor)
    }
    fn clear_points(&mut self) {
        self.accepted.clear();
        self.cursor = None;
        self.accepted_length_m = 0.;
    }
    fn require_active(&self) -> Result<MeasurementSpace, MeasurementError> {
        self.space.ok_or(MeasurementError::Inactive)
    }
    fn validate_point(&self, point: DVec3) -> Result<(), MeasurementError> {
        if !point.is_finite()
            || (self.space == Some(MeasurementSpace::Plan)
                && self.accepted.first().is_some_and(|p| p.z != point.z))
        {
            return Err(MeasurementError::InvalidPoint);
        }
        // Measurements do not construct geometry: a georeferenced CAD point is
        // not rejected by the modelling kernel's local construction-range guard.
        Ok(())
    }
    fn read_at(
        &self,
        cursor: Option<DVec3>,
    ) -> Result<Option<MeasurementReading>, MeasurementError> {
        let Some(&last) = self.accepted.last() else {
            return Ok(None);
        };
        let position = cursor.unwrap_or(last);
        let delta = position - last;
        let projection = delta.x.hypot(delta.y);
        let distance = projection.hypot(delta.z);
        let cumulative = self.accepted_length_m + distance;
        let area = (self.space == Some(MeasurementSpace::Plan))
            .then(|| self.plan_area(position))
            .flatten();
        if !delta.is_finite()
            || !distance.is_finite()
            || !cumulative.is_finite()
            || area.is_some_and(|v| !v.is_finite())
        {
            return Err(MeasurementError::NonFiniteResult);
        }
        Ok(Some(MeasurementReading {
            delta_m: delta,
            distance_m: distance,
            xy_projection_m: projection,
            cumulative_m: cumulative,
            algebraic_plan_area_m2: area,
            position_m: position,
        }))
    }
    fn plan_area(&self, cursor: DVec3) -> Option<f64> {
        let first = *self.accepted.first()?;
        let append = self.accepted.last().copied() != Some(cursor);
        if self.accepted.len() < 2 {
            return None;
        }
        if self.accepted.len() + usize::from(append) < 3 {
            return Some(0.);
        }
        // Translate before cross products. Large absolute CAD coordinates must
        // not cancel away a small local polygon's area.
        let mut sum = 0.;
        let mut compensation = 0.;
        let mut previous = first;
        for point in self
            .accepted
            .iter()
            .copied()
            .skip(1)
            .chain(append.then_some(cursor))
        {
            let a = previous - first;
            let b = point - first;
            let term = a.x * b.y - a.y * b.x;
            let corrected = term - compensation;
            let next = sum + corrected;
            compensation = (next - sum) - corrected;
            sum = next;
            previous = point;
        }
        Some(sum.abs() * 0.5)
    }
}

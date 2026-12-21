//! Persistent camera parameters and original, bounded projection mathematics.
//!
//! This module owns no project, renderer, navigation session or files. A host stores
//! CameraSpec once in its authoritative document and derives a snapshot for the
//! current aspect. Saving a camera is explicit; navigating never mutates this spec.
use glam::{DMat4, DVec3, DVec4};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const CAMERA_DERIVATION_VERSION: u32 = 1;
pub const MAX_CAMERAS: usize = 256;
pub const MAX_COORDINATE_M: f64 = 10_000_000.;
pub const MIN_TARGET_DISTANCE_M: f64 = 0.0001;
pub const MAX_DEPTH_RATIO: f64 = 100_000_000.;
/// Thin clipping slabs also make depth coefficients ill-conditioned. Bound
/// their absolute and relative separation; finite matrix entries alone do not
/// guarantee that near/far points still map to NDC depths zero and one.
pub const MIN_DEPTH_SPAN_M: f64 = 0.000001;
pub const MIN_RELATIVE_DEPTH_SPAN: f64 = 0.000001;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Projection {
    Perspective { vertical_fov_degrees: f64 },
    Orthographic { vertical_span_m: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraSpec {
    /// Absolute project XYZ in metres, independent of viewport aspect.
    pub eye_m: [f64; 3],
    pub target_m: [f64; 3],
    /// Unit world direction hint. The derived up is perpendicular to the view.
    pub up: [f64; 3],
    pub projection: Projection,
    /// Positive distances along the forward axis, not spherical ray distances.
    pub near_m: f64,
    pub far_m: f64,
}

/// Columns, not rows; right-handed view, NDC depth 0..1 (wgpu convention).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CameraSnapshot {
    pub derivation_version: u32,
    pub aspect: f64,
    pub eye_m: [f64; 3],
    pub target_m: [f64; 3],
    pub right: [f64; 3],
    pub up: [f64; 3],
    pub forward: [f64; 3],
    pub view: [[f64; 4]; 4],
    pub projection: [[f64; 4]; 4],
    pub view_projection: [[f64; 4]; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ProjectedPoint {
    pub ndc: [f64; 3],
    /// Signed forward-axis distance; negative means behind the eye.
    pub depth_m: f64,
    pub inside_frustum: bool,
}

/// Segment of a picking ray inside the clipping volume. Surface queries must
/// honour t_max_m; an infinite ray would select geometry beyond the far plane.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CameraRay {
    pub origin_m: [f64; 3],
    pub direction: [f64; 3],
    pub t_max_m: f64,
}

struct Frame {
    eye: DVec3,
    right: DVec3,
    up: DVec3,
    forward: DVec3,
}

fn valid_world(point: [f64; 3]) -> bool {
    point
        .iter()
        .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE_M)
}

fn validate_aspect(aspect: f64) -> Result<(), String> {
    if !aspect.is_finite() || !(0.01..=100.).contains(&aspect) {
        return Err("Camera aspect must be within 0.01..100".into());
    }
    Ok(())
}

impl CameraSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.frame().map(|_| ())
    }

    fn frame(&self) -> Result<Frame, String> {
        if !valid_world(self.eye_m) || !valid_world(self.target_m) {
            return Err(
                "Camera eye and target must be finite supported project coordinates".into(),
            );
        }
        let eye = DVec3::from_array(self.eye_m);
        let delta = DVec3::from_array(self.target_m) - eye;
        let distance = delta.length();
        if distance < MIN_TARGET_DISTANCE_M {
            return Err("Camera eye and target are too close".into());
        }
        let hint = DVec3::from_array(self.up);
        if !hint.is_finite() || (hint.length() - 1.).abs() > 1e-6 {
            return Err("Camera up must be a finite unit direction".into());
        }
        let forward = delta / distance;
        let cross = forward.cross(hint);
        if cross.length() < 1e-6 {
            return Err(
                "Camera up must not be parallel or nearly parallel to its direction".into(),
            );
        }
        if !self.near_m.is_finite()
            || !(0.0001..=1_000_000.).contains(&self.near_m)
            || !self.far_m.is_finite()
            || self.far_m <= self.near_m
            || self.far_m > 10_000_000.
            || self.far_m / self.near_m > MAX_DEPTH_RATIO
            || self.far_m - self.near_m < MIN_DEPTH_SPAN_M.max(self.far_m * MIN_RELATIVE_DEPTH_SPAN)
        {
            return Err("Camera clipping distances or depth ratio exceed supported limits; depth span must be at least max(0.000001 m, far × 0.000001)".into());
        }
        match self.projection {
            Projection::Perspective {
                vertical_fov_degrees,
            } => {
                if !vertical_fov_degrees.is_finite()
                    || !(1.0..=175.).contains(&vertical_fov_degrees)
                {
                    return Err("Vertical camera field of view must be 1..175 degrees".into());
                }
            }
            Projection::Orthographic { vertical_span_m } => {
                if !vertical_span_m.is_finite() || !(0.0001..=1_000_000.).contains(&vertical_span_m)
                {
                    return Err("Orthographic vertical span must be 0.0001..1000000 metres".into());
                }
            }
        }
        let right = cross.normalize();
        Ok(Frame {
            eye,
            right,
            up: right.cross(forward),
            forward,
        })
    }

    fn projection_matrix(&self, aspect: f64) -> DMat4 {
        match self.projection {
            Projection::Perspective {
                vertical_fov_degrees,
            } => {
                let f = 1. / (vertical_fov_degrees.to_radians() * 0.5).tan();
                let z = self.far_m / (self.near_m - self.far_m);
                DMat4::from_cols(
                    DVec4::new(f / aspect, 0., 0., 0.),
                    DVec4::new(0., f, 0., 0.),
                    DVec4::new(0., 0., z, -1.),
                    DVec4::new(0., 0., z * self.near_m, 0.),
                )
            }
            Projection::Orthographic { vertical_span_m } => {
                let z = 1. / (self.near_m - self.far_m);
                DMat4::from_cols(
                    DVec4::new(2. / (vertical_span_m * aspect), 0., 0., 0.),
                    DVec4::new(0., 2. / vertical_span_m, 0., 0.),
                    DVec4::new(0., 0., z, 0.),
                    DVec4::new(0., 0., self.near_m * z, 1.),
                )
            }
        }
    }

    pub fn snapshot(&self, aspect: f64) -> Result<CameraSnapshot, String> {
        validate_aspect(aspect)?;
        let f = self.frame()?;
        let view = DMat4::from_cols(
            DVec4::new(f.right.x, f.up.x, -f.forward.x, 0.),
            DVec4::new(f.right.y, f.up.y, -f.forward.y, 0.),
            DVec4::new(f.right.z, f.up.z, -f.forward.z, 0.),
            DVec4::new(
                -f.right.dot(f.eye),
                -f.up.dot(f.eye),
                f.forward.dot(f.eye),
                1.,
            ),
        );
        let projection = self.projection_matrix(aspect);
        let view_projection = projection * view;
        if !view.is_finite() || !projection.is_finite() || !view_projection.is_finite() {
            return Err("Camera matrix exceeds finite computation limits".into());
        }
        Ok(CameraSnapshot {
            derivation_version: CAMERA_DERIVATION_VERSION,
            aspect,
            eye_m: self.eye_m,
            target_m: self.target_m,
            right: f.right.to_array(),
            up: f.up.to_array(),
            forward: f.forward.to_array(),
            view: view.to_cols_array_2d(),
            projection: projection.to_cols_array_2d(),
            view_projection: view_projection.to_cols_array_2d(),
        })
    }

    /// Relative subtraction precedes dot products for large translated models.
    /// Result is camera XYZ metres, forward objects having negative Z.
    pub fn world_to_view(&self, world_m: [f64; 3]) -> Result<[f64; 3], String> {
        if !valid_world(world_m) {
            return Err("Projected point is outside supported world coordinates".into());
        }
        let f = self.frame()?;
        let p = DVec3::from_array(world_m) - f.eye;
        Ok([p.dot(f.right), p.dot(f.up), -p.dot(f.forward)])
    }

    /// Returns unclamped NDC even outside the frustum; the eye plane has no
    /// finite perspective image and is rejected. No scene occlusion is inferred.
    pub fn project(&self, world_m: [f64; 3], aspect: f64) -> Result<ProjectedPoint, String> {
        validate_aspect(aspect)?;
        let p = DVec3::from_array(self.world_to_view(world_m)?);
        let clip = self.projection_matrix(aspect) * p.extend(1.);
        if clip.w == 0. {
            return Err("Point lies on the perspective eye plane".into());
        }
        let ndc = clip.truncate() / clip.w;
        if !ndc.is_finite() {
            return Err("Point has no finite camera projection".into());
        }
        let depth = -p.z;
        Ok(ProjectedPoint {
            ndc: ndc.to_array(),
            depth_m: depth,
            inside_frustum: depth >= self.near_m
                && depth <= self.far_m
                && ndc.x.abs() <= 1.
                && ndc.y.abs() <= 1.,
        })
    }

    /// NDC is screen-local, X right/Y up, within [-1,1]. Avoids inverse-matrix
    /// cancellation and returns a finite segment from near to far plane.
    pub fn ray(&self, ndc: [f64; 2], aspect: f64) -> Result<CameraRay, String> {
        validate_aspect(aspect)?;
        if ndc.iter().any(|v| !v.is_finite() || v.abs() > 1.) {
            return Err("Camera ray NDC must be finite and within -1..1".into());
        }
        let f = self.frame()?;
        let (origin, direction, distance) = match self.projection {
            Projection::Perspective {
                vertical_fov_degrees,
            } => {
                let tangent = (vertical_fov_degrees.to_radians() * 0.5).tan();
                let toward =
                    f.forward + f.right * (ndc[0] * tangent * aspect) + f.up * (ndc[1] * tangent);
                let factor = toward.length();
                (
                    f.eye + toward * self.near_m,
                    toward / factor,
                    (self.far_m - self.near_m) * factor,
                )
            }
            Projection::Orthographic { vertical_span_m } => (
                f.eye
                    + f.right * (ndc[0] * vertical_span_m * aspect * 0.5)
                    + f.up * (ndc[1] * vertical_span_m * 0.5)
                    + f.forward * self.near_m,
                f.forward,
                self.far_m - self.near_m,
            ),
        };
        if !origin.is_finite() || !direction.is_finite() || !distance.is_finite() {
            return Err("Camera ray exceeds finite computation limits".into());
        }
        Ok(CameraRay {
            origin_m: origin.to_array(),
            direction: direction.to_array(),
            t_max_m: distance,
        })
    }

    /// Capture the legacy orbit camera ONCE at this aspect. Its shorter-axis
    /// span is converted to an actual eye; subsequent aspect changes never move
    /// the saved eye. Do not adapt back: arbitrary roll/FOV/orthographic cameras
    /// cannot be represented by the old yaw/pitch/span session fields.
    pub fn from_legacy(camera: &crate::geometry::Camera, aspect: f64) -> Result<Self, String> {
        validate_aspect(aspect)?;
        if !camera.yaw.is_finite()
            || !camera.pitch.is_finite()
            || !camera.span.is_finite()
            || camera.span <= 0.
        {
            return Err("Legacy camera has invalid orbit parameters".into());
        }
        let eye = camera.eye(aspect);
        let distance = camera.vertical_span(aspect) / (2. * 22.5_f64.to_radians().tan());
        let far_m = (distance * 4.).max(1000.);
        let result = Self {
            eye_m: eye.to_array(),
            target_m: camera.target.to_array(),
            up: [0., 0., 1.],
            projection: Projection::Perspective {
                vertical_fov_degrees: 45.,
            },
            near_m: (far_m / 20000.).max(0.05),
            far_m,
        };
        result.validate()?;
        Ok(result)
    }
}

impl Default for CameraSpec {
    fn default() -> Self {
        Self {
            eye_m: [18., -18., 12.],
            target_m: [4., 3., 1.5],
            up: [0., 0., 1.],
            projection: Projection::Perspective {
                vertical_fov_degrees: 45.,
            },
            near_m: 0.1,
            far_m: 1000.,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SavedCamera {
    pub id: u64,
    pub name: String,
    pub spec: CameraSpec,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewpointDocument {
    #[serde(default)]
    pub next_id: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cameras: Vec<SavedCamera>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<crate::viewpoint_projections::SectionViewpoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elevations: Vec<crate::viewpoint_projections::ElevationViewpoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interior_elevations: Vec<crate::viewpoint_projections::InteriorElevationGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<crate::viewpoint_projections::DetailViewpoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documents_3d: Vec<crate::viewpoint_projections::Document3dViewpoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placed_drawings: Vec<crate::drawing_instance::PlacedDrawing>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CameraEdit {
    Create {
        name: String,
        spec: CameraSpec,
    },
    Update {
        id: u64,
        expected_name: String,
        name: String,
        spec: CameraSpec,
    },
    Remove {
        id: u64,
        expected_name: String,
    },
}

fn validate_camera_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
        return Err(
            "Camera name must be nonblank, at most 256 UTF-8 bytes, without control characters"
                .into(),
        );
    }
    Ok(())
}

impl ViewpointDocument {
    pub fn is_empty(&self) -> bool {
        self.cameras.is_empty() && !self.has_extended_content()
    }

    pub fn has_extended_content(&self) -> bool {
        !self.sections.is_empty()
            || !self.elevations.is_empty()
            || !self.interior_elevations.is_empty()
            || !self.details.is_empty()
            || !self.documents_3d.is_empty()
            || !self.placed_drawings.is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.cameras.len() > MAX_CAMERAS {
            return Err("Saved camera count exceeds 256 limit".into());
        }
        let mut seen = std::collections::HashSet::new();
        let mut max_id = 0_u64;
        for camera in &self.cameras {
            if camera.id == 0 || !seen.insert(camera.id) {
                return Err("Saved camera IDs must be positive and unique".into());
            }
            validate_camera_name(&camera.name)?;
            camera.spec.validate()?;
            max_id = max_id.max(camera.id);
        }
        if max_id > 0 && self.next_id <= max_id {
            return Err("ViewpointDocument next_id must exceed all saved camera IDs".into());
        }
        Ok(())
    }

    fn allocate_id(&mut self) -> Result<u64, String> {
        let min_next = self
            .cameras
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("Camera ID exhausted")?;
        let id = self.next_id.max(min_next).max(1);
        self.next_id = id.checked_add(1).ok_or("Camera ID exhausted")?;
        Ok(id)
    }
}

pub fn apply(
    project: &crate::model::Project,
    edit: &CameraEdit,
) -> Result<(crate::drawings::DrawingDocument, Option<u64>), String> {
    let mut document = project.drawings.clone();
    let affected = match edit {
        CameraEdit::Create { name, spec } => {
            validate_camera_name(name)?;
            spec.validate()?;
            if document.viewpoints.cameras.len() >= MAX_CAMERAS {
                return Err("Saved camera count exceeds 256 limit".into());
            }
            let id = document.viewpoints.allocate_id()?;
            document.viewpoints.cameras.push(SavedCamera {
                id,
                name: name.clone(),
                spec: spec.clone(),
            });
            Some(id)
        }
        CameraEdit::Update {
            id,
            expected_name,
            name,
            spec,
        } => {
            validate_camera_name(name)?;
            spec.validate()?;
            let entry = document
                .viewpoints
                .cameras
                .iter_mut()
                .find(|c| c.id == *id)
                .ok_or("Camera does not exist")?;
            if entry.name != *expected_name {
                return Err("Camera name has changed; expected_name does not match".into());
            }
            entry.name = name.clone();
            entry.spec = spec.clone();
            Some(*id)
        }
        CameraEdit::Remove { id, expected_name } => {
            let index = document
                .viewpoints
                .cameras
                .iter()
                .position(|c| c.id == *id)
                .ok_or("Camera does not exist")?;
            if document.viewpoints.cameras[index].name != *expected_name {
                return Err("Camera name has changed; expected_name does not match".into());
            }
            document.viewpoints.cameras.remove(index);
            None
        }
    };
    document.viewpoints.validate()?;
    Ok((document, affected))
}

pub fn query(
    project: &crate::model::Project,
    aspect: Option<f64>,
) -> Result<serde_json::Value, String> {
    let aspect = aspect.unwrap_or(16. / 9.);
    validate_aspect(aspect)?;
    let mut rows = Vec::with_capacity(project.drawings.viewpoints.cameras.len());
    for camera in &project.drawings.viewpoints.cameras {
        let snapshot = camera.spec.snapshot(aspect)?;
        rows.push(serde_json::json!({
            "id": camera.id,
            "name": camera.name,
            "spec": camera.spec,
            "snapshot": snapshot,
        }));
    }
    Ok(serde_json::json!({
        "cameras": rows,
        "aspect": aspect,
        "units": {"length": "m", "angle": "degrees"},
    }))
}

#[cfg(test)]
mod tests;

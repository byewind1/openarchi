//! Confirmed 3D view clipping settings and pure semantic edits. Interaction
//! previews borrow this document; they never replace the authoritative Project.
use crate::{command::ModelCommand, model::Project, surfaces::SurfaceId};
use glam::{DQuat, DVec3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MAX_CUTTING_PLANES: usize = 9;

/// A closed retained halfspace: normal dot position_m <= offset_m.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CuttingPlane {
    #[schemars(range(min = 1))]
    pub id: u64,
    pub normal: [f64; 3],
    pub offset_m: f64,
}
impl CuttingPlane {
    /// Normalize the entire equation, not just its normal.
    pub fn new(id: u64, normal: [f64; 3], offset_m: f64) -> Result<Self, String> {
        let n = DVec3::from_array(normal);
        let length = n.length();
        if !n.is_finite() || !length.is_finite() || length < 1e-12 || !offset_m.is_finite() {
            return Err("Cutting plane requires a finite nonzero normal and finite offset".into());
        }
        let plane = Self {
            id,
            normal: (n / length).to_array(),
            offset_m: offset_m / length,
        };
        plane.validate()?;
        Ok(plane)
    }
    pub fn validate(&self) -> Result<(), String> {
        let n = DVec3::from_array(self.normal);
        if self.id == 0
            || !n.is_finite()
            || (n.length_squared() - 1.).abs() > 1e-9
            || !self.offset_m.is_finite()
            || self.offset_m.abs() > crate::precision::LOCAL_COORDINATE_LIMIT_M * 3_f64.sqrt()
        {
            return Err(
                "Invalid cutting plane identity, unit normal or project-space offset".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CutSurfaceAttributes {
    pub use_element_attributes: bool,
    /// A project surface ID (built-in legacy surface names are also accepted).
    #[schemars(schema_with = "surface_id_schema")]
    pub surface: SurfaceId,
    /// Project cut contour pen, 1 through 255.
    #[schemars(range(min = 1, max = 255))]
    pub pen: u16,
}
fn surface_id_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "anyOf": [
            {"type": "integer", "minimum": 1, "maximum": 4294967295_u64},
            {"type": "string", "minLength": 1,
             "description": "Built-in legacy surface name accepted by the shared SurfaceId parser; read get_context for project surfaces."}
        ]
    })
}
impl Default for CutSurfaceAttributes {
    fn default() -> Self {
        Self {
            use_element_attributes: true,
            surface: SurfaceId::Concrete,
            pen: 1,
        }
    }
}
impl CutSurfaceAttributes {
    pub fn validate(&self) -> Result<(), String> {
        if self.surface.0 == 0 || !(1..=255).contains(&self.pen) {
            return Err("Cut surface requires an existing surface and a pen from 1 to 255".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CutawayDocument {
    pub enabled: bool,
    pub show_planes: bool,
    #[schemars(length(max = 9))]
    pub planes: Vec<CuttingPlane>,
    /// Monotonic within confirmed document history; deleting planes never resets it.
    #[schemars(range(min = 1))]
    pub next_id: u64,
    pub attributes: CutSurfaceAttributes,
}
impl Default for CutawayDocument {
    fn default() -> Self {
        Self {
            enabled: false,
            show_planes: true,
            planes: Vec::new(),
            next_id: 1,
            attributes: CutSurfaceAttributes::default(),
        }
    }
}
impl CutawayDocument {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn active_planes(&self) -> &[CuttingPlane] {
        if self.enabled { &self.planes } else { &[] }
    }
    pub fn validate(&self) -> Result<(), String> {
        self.attributes.validate()?;
        if self.planes.len() > MAX_CUTTING_PLANES || self.next_id == 0 {
            return Err("A 3D Cutaway supports at most nine cutting planes".into());
        }
        let mut ids = std::collections::BTreeSet::new();
        for plane in &self.planes {
            plane.validate()?;
            if !ids.insert(plane.id) || plane.id >= self.next_id {
                return Err("Cutting plane IDs must be unique and below the next identity".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CutawayEdit {
    SetEnabled {
        enabled: bool,
    },
    SetShowPlanes {
        show_planes: bool,
    },
    AddPlane {
        normal: [f64; 3],
        offset_m: f64,
    },
    SetPlane {
        id: u64,
        normal: [f64; 3],
        offset_m: f64,
    },
    /// Signed movement along the plane's unit normal, in metres.
    OffsetPlane {
        id: u64,
        distance_m: f64,
    },
    /// Right-hand rotation about an explicit project-space line.
    RotatePlane {
        id: u64,
        origin: [f64; 3],
        axis: [f64; 3],
        angle_degrees: f64,
    },
    ReversePlane {
        id: u64,
    },
    DeletePlane {
        id: u64,
    },
    DeleteAll,
    SetAttributes {
        attributes: CutSurfaceAttributes,
    },
}
impl CutawayEdit {
    pub fn apply(&self, document: &CutawayDocument) -> Result<CutawayDocument, String> {
        document.validate()?;
        let mut result = document.clone();
        let plane = |document: &CutawayDocument, id| {
            document
                .planes
                .iter()
                .position(|plane| plane.id == id)
                .ok_or_else(|| "Cutting plane does not exist".to_owned())
        };
        match self {
            Self::SetEnabled { enabled } => result.enabled = *enabled,
            Self::SetShowPlanes { show_planes } => result.show_planes = *show_planes,
            Self::AddPlane { normal, offset_m } => {
                if !result.enabled {
                    return Err("Enable 3D Cutaway before adding a cutting plane".into());
                }
                if result.planes.len() >= MAX_CUTTING_PLANES {
                    return Err("A 3D Cutaway supports at most nine cutting planes".into());
                }
                let next = result
                    .next_id
                    .checked_add(1)
                    .ok_or("Cutting plane identity exhausted")?;
                result
                    .planes
                    .push(CuttingPlane::new(result.next_id, *normal, *offset_m)?);
                result.next_id = next;
            }
            Self::SetPlane {
                id,
                normal,
                offset_m,
            } => {
                let index = plane(&result, *id)?;
                result.planes[index] = CuttingPlane::new(*id, *normal, *offset_m)?;
            }
            Self::OffsetPlane { id, distance_m } => {
                let index = plane(&result, *id)?;
                result.planes[index].offset_m += distance_m;
            }
            Self::RotatePlane {
                id,
                origin,
                axis,
                angle_degrees,
            } => {
                let index = plane(&result, *id)?;
                let origin = DVec3::from_array(*origin);
                let axis = DVec3::from_array(*axis);
                let length = axis.length();
                if !origin.is_finite()
                    || origin.abs().max_element() >= crate::precision::LOCAL_COORDINATE_LIMIT_M
                    || !axis.is_finite()
                    || !length.is_finite()
                    || length < 1e-12
                    || !angle_degrees.is_finite()
                    || angle_degrees.abs() > 3600.
                {
                    return Err("Cutting plane rotation requires a finite project-space origin, nonzero axis and angle within +/-3600 degrees".into());
                }
                let old = &result.planes[index];
                let n = DVec3::from_array(old.normal);
                let rotated = DQuat::from_axis_angle(axis / length, angle_degrees.to_radians()) * n;
                result.planes[index] = CuttingPlane::new(
                    *id,
                    rotated.to_array(),
                    old.offset_m + (rotated - n).dot(origin),
                )?;
            }
            Self::ReversePlane { id } => {
                let index = plane(&result, *id)?;
                let old = &result.planes[index];
                result.planes[index] =
                    CuttingPlane::new(*id, old.normal.map(|v| -v), -old.offset_m)?;
            }
            Self::DeletePlane { id } => {
                let index = plane(&result, *id)?;
                result.planes.remove(index);
            }
            Self::DeleteAll => result.planes.clear(),
            Self::SetAttributes { attributes } => result.attributes = attributes.clone(),
        }
        result.validate()?;
        Ok(result)
    }
    pub fn command(&self, project: &Project) -> Result<ModelCommand, String> {
        self.command_with_surfaces(project, &project.surfaces)
    }
    pub(crate) fn command_with_surfaces(
        &self,
        project: &Project,
        surfaces: &crate::surfaces::SurfaceLibrary,
    ) -> Result<ModelCommand, String> {
        let mut plan = project.plan_options.clone();
        plan.cutaway = self.apply(&plan.cutaway)?;
        if surfaces.surface(plan.cutaway.attributes.surface).is_none() {
            return Err("Cut surface is missing from the project surface library".into());
        }
        Ok(ModelCommand::SetOptions {
            plan: Some(plan),
            design: None,
            guide: None,
            grid: None,
        })
    }
}

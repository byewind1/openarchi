//! Discovery envelope only: opaque data is immediately decoded into the same Geometry.
use super::*;
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisteredGeometry {
    /// Exact command name from search_commands. Inspect its parameters_schema before preparing.
    pub command: String,
    /// Data constrained by the live per-command parameters_schema; no type key or executable code.
    pub parameters: serde_json::Map<String, Value>,
}
impl RegisteredGeometry {
    fn resolve(&self) -> Result<Geometry, String> {
        if !COMMANDS.contains(&self.command.as_str()) {
            return Err(format!("COMMAND_NOT_FOUND: {}", self.command));
        }
        if self.parameters.contains_key("type") {
            return Err("The type discriminator belongs to command, not parameters".into());
        }
        let mut fields = self.parameters.clone();
        fields.insert("type".into(), json!(self.command));
        serde_json::from_value(Value::Object(fields))
            .map_err(|e| format!("INVALID_COMMAND_PARAMETERS {}: {e}", self.command))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisteredCreate {
    pub name: String,
    pub story: u32,
    pub layer: u32,
    /// Built-in material name or a project surface name/ID.
    pub material: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "is_false_registered")]
    pub manual_lock: bool,
    pub geometry: RegisteredGeometry,
}
fn is_false_registered(value: &bool) -> bool {
    !*value
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum RegisteredEdit {
    UpsertSurface {
        name: String,
        color: [u8; 3],
        transparency: u8,
    },
    Worksheet {
        edit: crate::worksheet::WorksheetEdit,
    },
    ImportSurfaces {
        candidate_ids: Vec<String>,
    },
    CopyGsm {
        targets: Vec<u64>,
        offset: XY,
        #[serde(default = "one_copy")]
        copies: usize,
    },
    PatchSpatial {
        target: Reference,
        patch: crate::spatial_edit::SpatialPatch,
    },
    Constraint {
        edit: crate::constraints::Edit,
    },
    MassSpace {
        edit: crate::mass_spaces::Edit,
    },
    Diagram {
        edit: crate::diagrams::Edit,
    },
    Terrain {
        edit: crate::site::terrain::Edit,
    },
    Evidence {
        edit: crate::evidence::EvidenceEdit,
    },
    Program {
        edit: crate::program::ProgramEdit,
    },
    ApplySiteBoundary {
        proposal: crate::site::boundary::BoundaryProposal,
    },
    DetachSiteBoundary,
    ApplySiteControlRegion {
        proposal: crate::site::boundary::BoundaryProposal,
    },
    DetachSiteControlRegion,
    SetSiteContext {
        context: crate::site::SiteContext,
    },
    Set3dStyle {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<crate::view_settings::Model3dStyle>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zone_3d_display: Option<crate::view_settings::Zone3dDisplayMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line_width_px: Option<u8>,
    },
    Cutaway {
        edit: crate::cutaway::CutawayEdit,
    },
    /// Modify one existing story's absolute project elevation in metres
    /// (set_story_elevation / story_elevation). Single or batch edits are allowed.
    SetStoryElevation {
        story: u32,
        elevation: f64,
    },
    /// Append one new story with an absolute elevation (add_story), including
    /// negative valley levels and independent roof-only levels.
    AddStory {
        name: String,
        elevation: f64,
    },
    Move {
        targets: Vec<Reference>,
        offset: XY,
    },
    /// Delete one or many existing elements in a single operation
    /// (`{"operation":"remove","targets":[...]}`), supported for single and batch
    /// removal. This is not a whole-model reset: there is no one-click clear.
    Remove {
        targets: Vec<Reference>,
    },
    Update {
        target: Reference,
        geometry: RegisteredGeometry,
    },
}
/// Version-1 registered batch for prepare_discovered_change. Supports single or
/// batch removal (`{"operation":"remove","targets":[...]}`) and editing an
/// existing story's absolute elevation (`set_story_elevation`, surfaced as
/// `story_elevation`) and appending a new story with a negative or independent
/// elevation (`add_story`). Creating a new story is supported through
/// `add_story`; clearing the whole model in one call is not supported.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveredBatch {
    #[schemars(range(min = 1, max = 1))]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_scopes: Option<Vec<String>>,
    #[serde(default)]
    pub creates: Vec<RegisteredCreate>,
    #[serde(default)]
    pub edits: Vec<RegisteredEdit>,
}
impl DiscoveredBatch {
    pub fn resolve(&self) -> Result<NativeBatch, String> {
        if self.version != 1 {
            return Err("Unsupported discovered command schema version".into());
        }
        if self.creates.len() + self.edits.len() > 512 {
            return Err("Native batch exceeds 512 commands".into());
        }
        let creates = self
            .creates
            .iter()
            .map(|c| {
                Ok(Create {
                    name: c.name.clone(),
                    story: c.story,
                    layer: c.layer,
                    material: c.material.clone(),
                    semantic_key: c.semantic_key.clone(),
                    scope: c.scope.clone(),
                    manual_lock: c.manual_lock,
                    geometry: c.geometry.resolve()?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let edits = self
            .edits
            .iter()
            .map(|e| {
                Ok(match e {
                    RegisteredEdit::UpsertSurface {
                        name,
                        color,
                        transparency,
                    } => Edit::UpsertSurface {
                        name: name.clone(),
                        color: *color,
                        transparency: *transparency,
                    },
                    RegisteredEdit::Worksheet { edit } => Edit::Worksheet { edit: edit.clone() },
                    RegisteredEdit::ImportSurfaces { candidate_ids } => Edit::ImportSurfaces {
                        candidate_ids: candidate_ids.clone(),
                    },
                    RegisteredEdit::CopyGsm {
                        targets,
                        offset,
                        copies,
                    } => Edit::CopyGsm {
                        targets: targets.clone(),
                        offset: *offset,
                        copies: *copies,
                    },
                    RegisteredEdit::PatchSpatial { target, patch } => Edit::PatchSpatial {
                        target: target.clone(),
                        patch: patch.clone(),
                    },
                    RegisteredEdit::Terrain { edit } => Edit::Terrain { edit: edit.clone() },
                    RegisteredEdit::Evidence { edit } => Edit::Evidence { edit: edit.clone() },
                    RegisteredEdit::MassSpace { edit } => Edit::MassSpace { edit: edit.clone() },
                    RegisteredEdit::Constraint { edit } => Edit::Constraint { edit: edit.clone() },
                    RegisteredEdit::Diagram { edit } => Edit::Diagram { edit: edit.clone() },
                    RegisteredEdit::Program { edit } => Edit::Program { edit: edit.clone() },
                    RegisteredEdit::ApplySiteBoundary { proposal } => Edit::ApplySiteBoundary {
                        proposal: proposal.clone(),
                    },
                    RegisteredEdit::DetachSiteBoundary => Edit::DetachSiteBoundary,
                    RegisteredEdit::ApplySiteControlRegion { proposal } => {
                        Edit::ApplySiteControlRegion {
                            proposal: proposal.clone(),
                        }
                    }
                    RegisteredEdit::DetachSiteControlRegion => Edit::DetachSiteControlRegion,
                    RegisteredEdit::SetSiteContext { context } => Edit::SetSiteContext {
                        context: context.clone(),
                    },
                    RegisteredEdit::Set3dStyle {
                        style,
                        zone_3d_display,
                        line_width_px,
                    } => Edit::Set3dStyle {
                        style: *style,
                        zone_3d_display: *zone_3d_display,
                        line_width_px: *line_width_px,
                    },
                    RegisteredEdit::Cutaway { edit } => Edit::Cutaway { edit: edit.clone() },
                    RegisteredEdit::SetStoryElevation { story, elevation } => {
                        Edit::SetStoryElevation {
                            story: *story,
                            elevation: *elevation,
                        }
                    }
                    RegisteredEdit::AddStory { name, elevation } => Edit::AddStory {
                        name: name.clone(),
                        elevation: *elevation,
                    },
                    RegisteredEdit::Move { targets, offset } => Edit::Move {
                        targets: targets.clone(),
                        offset: *offset,
                    },
                    RegisteredEdit::Remove { targets } => Edit::Remove {
                        targets: targets.clone(),
                    },
                    RegisteredEdit::Update { target, geometry } => Edit::Update {
                        target: target.clone(),
                        geometry: geometry.resolve()?,
                    },
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(NativeBatch {
            version: 1,
            allowed_scopes: self.allowed_scopes.clone(),
            creates,
            edits,
        })
    }
}
pub fn discovered_schema() -> Value {
    serde_json::to_value(schemars::schema_for!(DiscoveredBatch)).expect("schema serializes")
}

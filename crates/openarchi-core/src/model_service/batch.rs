//! Versioned request adapter. Geometry and transactions stay in ModelCommand/Editor.
use super::{ChangeError, PreparedChange, error, governance_error};
use crate::{
    command::ModelCommand,
    editor::Editor,
    governance::{ElementGovernanceUpdate, MutationPolicy},
    model::{Element, Point, Project, Shape},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const BATCH_CHANGE_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ElementReference {
    Existing(u64),
    Temporary(String),
}
/// An ordinary persistent element's fields, with controlled identity placeholders.
/// id must be zero; Opening.host_wall must be zero with an explicit host reference.
/// Lengths are SI metres; angle fields keep their established degree conventions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElementTemplate {
    pub element: Element,
    pub host: Option<ElementReference>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedElement {
    pub name: String,
    pub template: ElementTemplate,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReferencedCommand {
    Worksheet {
        edit: crate::worksheet::WorksheetEdit,
    },
    ImportSurfaces {
        candidate_ids: Vec<String>,
    },
    UpsertSurface {
        name: String,
        color: [u8; 3],
        transparency: u8,
    },
    SetGsmLibraries {
        sources: Vec<crate::gsm::catalog::Registration>,
    },
    ScriptRecord {
        record: crate::scripting::Record,
    },
    PatchSpatial {
        target: ElementReference,
        patch: crate::spatial_edit::SpatialPatch,
    },
    Constraint {
        edit: crate::constraints::Edit,
    },
    MassSpaces {
        edit: crate::mass_spaces::Edit,
    },
    Diagram {
        edit: crate::diagrams::Edit,
    },
    Publication {
        edit: crate::publication::Edit,
    },
    Camera {
        edit: crate::viewpoints::CameraEdit,
    },
    ViewpointExt {
        edit: crate::viewpoint_projections::ViewpointEdit,
    },
    PlacedDrawing {
        edit: crate::drawing_instance::DrawingEdit,
    },
    Rules {
        edit: crate::rules::RuleEdit,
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
        style: Option<crate::view_settings::Model3dStyle>,
        zone_3d_display: Option<crate::view_settings::Zone3dDisplayMode>,
        line_width_px: Option<u8>,
    },
    SetSchedules {
        schedules: Vec<crate::schedule::ScheduleDefinition>,
    },
    Cutaway {
        edit: crate::cutaway::CutawayEdit,
    },
    SetStoryElevation {
        story: u32,
        elevation: f64,
    },
    AddStory {
        name: String,
        elevation: f64,
    },
    Update {
        target: ElementReference,
        template: ElementTemplate,
    },
    Move {
        targets: Vec<ElementReference>,
        offset: Point,
    },
    Remove {
        targets: Vec<ElementReference>,
    },
}
/// Creates are resolved as one AddElements batch, then edits run in order.
/// Temporary references are local to this request, including forward hosts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchChange {
    pub version: u32,
    pub creates: Vec<NamedElement>,
    pub edits: Vec<ReferencedCommand>,
}
impl Default for BatchChange {
    fn default() -> Self {
        Self {
            version: BATCH_CHANGE_VERSION,
            creates: vec![],
            edits: vec![],
        }
    }
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
fn resolve(
    reference: &ElementReference,
    names: &BTreeMap<String, u64>,
    existing: &HashSet<u64>,
) -> Result<u64, ChangeError> {
    match reference {
        ElementReference::Existing(id) if *id != 0 && existing.contains(id) => Ok(*id),
        ElementReference::Temporary(name) if names.contains_key(name) => Ok(names[name]),
        _ => Err(error(
            "REFERENCE_NOT_FOUND",
            "Element reference is not present in the baseline or this batch",
        )),
    }
}
fn materialize(
    template: &ElementTemplate,
    id: u64,
    names: &BTreeMap<String, u64>,
    existing: &HashSet<u64>,
) -> Result<Element, ChangeError> {
    if template.element.id != 0 {
        return Err(error(
            "INVALID_TEMPLATE_ID",
            "Element template id must be zero",
        ));
    }
    let mut element = template.element.clone();
    element.id = id;
    match (&mut element.shape, &template.host) {
        (Shape::Opening { host_wall, .. }, Some(reference)) if *host_wall == 0 => {
            *host_wall = resolve(reference, names, existing)?;
        }
        (Shape::Opening { .. }, _) => {
            return Err(error(
                "INVALID_HOST_REFERENCE",
                "Opening template requires host_wall=0 and an explicit host reference",
            ));
        }
        (_, Some(_)) => {
            return Err(error(
                "INVALID_HOST_REFERENCE",
                "Only an opening accepts a host reference",
            ));
        }
        (_, None) => {}
    }
    Ok(element)
}
impl Editor {
    /// Resolve symbolic inputs and delegate all actual operations to prepare_change.
    /// No ID, selection, status, history or authoritative project is changed.
    pub fn prepare_batch_change(
        &self,
        expected_revision: u64,
        request: &BatchChange,
    ) -> Result<PreparedChange, ChangeError> {
        self.prepare_batch_change_admitted(expected_revision, request, None)
    }
    pub fn prepare_batch_change_admitted(
        &self,
        expected_revision: u64,
        request: &BatchChange,
        admission: Option<&crate::project_repository::constraints::ConstraintCommitGuard>,
    ) -> Result<PreparedChange, ChangeError> {
        let (commands, names) = self.resolve_batch_commands(expected_revision, request)?;
        let mut prepared = match admission {
            Some(guard) => self.prepare_constraint_change(expected_revision, commands, guard)?,
            None => self.prepare_change(expected_revision, commands)?,
        };
        prepared.batch_input = Some(
            crate::derived_geometry::input_fingerprint(request, 0.)
                .map_err(|m| error("INVALID_BATCH_INPUT", m))?,
        );
        prepared.resolved_references = names;
        Ok(prepared)
    }
    pub fn resolve_batch_commands(
        &self,
        expected_revision: u64,
        request: &BatchChange,
    ) -> Result<(Vec<ModelCommand>, BTreeMap<String, u64>), ChangeError> {
        if expected_revision != self.revision {
            return Err(error(
                "REVISION_CONFLICT",
                "Model changed before preparation",
            ));
        }
        if request.version != BATCH_CHANGE_VERSION {
            return Err(error(
                "UNSUPPORTED_BATCH_VERSION",
                "Unsupported batch request version",
            ));
        }
        if request.creates.len() > 100_000 || request.edits.len() > 100_000 {
            return Err(error(
                "INVALID_BATCH_SIZE",
                "Batch exceeds 100000 creates or edits",
            ));
        }
        if request
            .edits
            .iter()
            .any(|e| matches!(e, ReferencedCommand::Worksheet { .. }))
            && (!request.creates.is_empty()
                || request
                    .edits
                    .iter()
                    .any(|e| !matches!(e, ReferencedCommand::Worksheet { .. })))
        {
            return Err(error(
                "WORKSHEET_REQUIRES_SEPARATE_BATCH",
                "Worksheet edits cannot share a batch with element or other settings edits",
            ));
        }
        let existing: HashSet<_> = self.project.elements.iter().map(|e| e.id).collect();
        let mut names = BTreeMap::new();
        let mut next_id = self.project.next_id;
        for create in &request.creates {
            if !valid_name(&create.name) {
                return Err(error(
                    "INVALID_TEMPORARY_NAME",
                    "Temporary names require 1-64 ASCII letters, digits, underscore, dot or hyphen",
                ));
            }
            if names.contains_key(&create.name) {
                return Err(error(
                    "DUPLICATE_TEMPORARY_NAME",
                    "Temporary name is already declared",
                ));
            }
            if next_id == 0 || existing.contains(&next_id) {
                return Err(error(
                    "INVALID_ELEMENT_ID",
                    "Project next_id cannot allocate a fresh identity",
                ));
            }
            let id = next_id;
            next_id = next_id
                .checked_add(1)
                .ok_or_else(|| error("ID_EXHAUSTED", "Element identity cannot advance"))?;
            names.insert(create.name.clone(), id);
        }
        let mut commands = Vec::new();
        if !request.creates.is_empty() {
            let elements = request
                .creates
                .iter()
                .map(|c| materialize(&c.template, names[&c.name], &names, &existing))
                .collect::<Result<_, _>>()?;
            commands.push(ModelCommand::AddElements {
                elements,
                group: false,
            });
        }
        // Settings edits compose in request order, before the disposable Editor
        // executes them. A fresh clone of the original Project for each edit
        // would overwrite earlier settings in this same atomic batch.
        let mut plan = self.project.plan_options.clone();
        let mut surface_library = self.project.surfaces.clone();
        let mut surface_library_changed = false;
        // Apply surface-table edits first in request order. One SetSurfaces is
        // placed before AddElements below so a create can reference a surface
        // allocated by an UpsertSurface in the same atomic batch.
        for edit in &request.edits {
            match edit {
                ReferencedCommand::UpsertSurface {
                    name,
                    color,
                    transparency,
                } => {
                    surface_library
                        .upsert_named(name, *color, *transparency)
                        .map_err(|message| error("VALIDATION_FAILED", message))?;
                    surface_library_changed = true;
                }
                ReferencedCommand::ImportSurfaces { candidate_ids } => {
                    if candidate_ids.is_empty() || candidate_ids.len() > 32 {
                        return Err(error("VALIDATION_FAILED", "Import 1–32 surfaces at a time"));
                    }
                    for id in candidate_ids {
                        crate::gsm::surface_catalog::resolve(id)
                            .map_err(|e| error("VALIDATION_FAILED", e))?
                            .add_to(&mut surface_library)
                            .map_err(|e| error("VALIDATION_FAILED", e))?;
                    }
                    surface_library_changed = true;
                }
                _ => {}
            }
        }
        let mut worksheet_document = None;
        for edit in &request.edits {
            commands.push(match edit {
                ReferencedCommand::UpsertSurface { .. }
                | ReferencedCommand::ImportSurfaces { .. } => continue,
                ReferencedCommand::Worksheet { edit } => {
                    let baseline = worksheet_document
                        .as_ref()
                        .unwrap_or(&self.project.drawings);
                    let (document, _) =
                        crate::worksheet::plan_document(&self.project, baseline, edit)
                            .map_err(|message| error("INVALID_WORKSHEET", message))?;
                    worksheet_document = Some(document.clone());
                    ModelCommand::SetDrawings { document }
                }
                ReferencedCommand::PatchSpatial { target, patch } => {
                    ModelCommand::PatchSpatialElement {
                        id: resolve(target, &names, &existing)?,
                        patch: patch.clone(),
                    }
                }
                ReferencedCommand::MassSpaces { edit } => {
                    ModelCommand::MassSpaces { edit: edit.clone() }
                }
                ReferencedCommand::Diagram { edit } => ModelCommand::Diagram { edit: edit.clone() },
                ReferencedCommand::Publication { edit } => {
                    ModelCommand::Publication { edit: edit.clone() }
                }
                ReferencedCommand::Camera { edit } => ModelCommand::Camera { edit: edit.clone() },
                ReferencedCommand::ViewpointExt { edit } => {
                    ModelCommand::ViewpointExt { edit: edit.clone() }
                }
                ReferencedCommand::PlacedDrawing { edit } => {
                    ModelCommand::PlacedDrawing { edit: edit.clone() }
                }
                ReferencedCommand::Terrain { edit } => ModelCommand::Terrain { edit: edit.clone() },
                ReferencedCommand::Constraint { edit } => {
                    ModelCommand::Constraint { edit: edit.clone() }
                }
                ReferencedCommand::Rules { edit } => ModelCommand::Rules { edit: edit.clone() },
                ReferencedCommand::ScriptRecord { record } => ModelCommand::ScriptRecord {
                    record: record.clone(),
                },
                ReferencedCommand::Evidence { edit } => {
                    ModelCommand::Evidence { edit: edit.clone() }
                }
                ReferencedCommand::Program { edit } => ModelCommand::Program { edit: edit.clone() },
                ReferencedCommand::ApplySiteBoundary { proposal } => {
                    ModelCommand::ApplySiteBoundary {
                        proposal: proposal.clone(),
                    }
                }
                ReferencedCommand::DetachSiteBoundary => ModelCommand::DetachSiteBoundary,
                ReferencedCommand::ApplySiteControlRegion { proposal } => {
                    ModelCommand::ApplySiteControlRegion {
                        proposal: proposal.clone(),
                    }
                }
                ReferencedCommand::DetachSiteControlRegion => ModelCommand::DetachSiteControlRegion,
                ReferencedCommand::SetGsmLibraries { sources } => ModelCommand::SetGsmLibraries {
                    sources: sources.clone(),
                },
                ReferencedCommand::SetSiteContext { context } => ModelCommand::SetSiteContext {
                    context: context.clone(),
                },
                ReferencedCommand::Set3dStyle {
                    style,
                    zone_3d_display,
                    line_width_px,
                } => {
                    if style.is_none() && zone_3d_display.is_none() && line_width_px.is_none() {
                        return Err(error(
                            "INVALID_PROPOSAL",
                            "set3d_style requires at least one of style (wireframe|hidden_line|shaded|shaded_with_edges), zone_3d_display (hidden|wireframe|translucent) or line_width_px (1..=5)",
                        ));
                    }
                    if let Some(style) = style {
                        plan.model_3d_style = *style;
                    }
                    if let Some(zone_3d_display) = zone_3d_display {
                        plan.zone_3d_display = *zone_3d_display;
                    }
                    if let Some(width_px) = line_width_px {
                        plan.line_width_px = crate::view_settings::clamp_line_width_px(*width_px);
                    }
                    ModelCommand::SetOptions {
                        plan: Some(plan.clone()),
                        design: None,
                        guide: None,
                        grid: None,
                    }
                }
                ReferencedCommand::SetSchedules { schedules } => ModelCommand::SetSchedules {
                    schedules: schedules.clone(),
                },
                ReferencedCommand::Cutaway { edit } => {
                    plan.cutaway = edit
                        .apply(&plan.cutaway)
                        .map_err(|message| error("INVALID_CUTAWAY", message))?;
                    if self
                        .project
                        .surfaces
                        .surface(plan.cutaway.attributes.surface)
                        .is_none()
                    {
                        return Err(error(
                            "INVALID_CUTAWAY",
                            "Cut surface is missing from the project surface library",
                        ));
                    }
                    ModelCommand::SetOptions {
                        plan: Some(plan.clone()),
                        design: None,
                        guide: None,
                        grid: None,
                    }
                }
                ReferencedCommand::SetStoryElevation { story, elevation } => {
                    ModelCommand::SetStoryElevation {
                        story: *story,
                        elevation: *elevation,
                    }
                }
                ReferencedCommand::AddStory { name, elevation } => ModelCommand::AddStory {
                    name: name.clone(),
                    elevation: *elevation,
                },
                ReferencedCommand::Update { target, template } => ModelCommand::UpdateElement {
                    element: materialize(
                        template,
                        resolve(target, &names, &existing)?,
                        &names,
                        &existing,
                    )?,
                },
                ReferencedCommand::Move { targets, offset } => ModelCommand::MoveElements {
                    ids: targets
                        .iter()
                        .map(|r| resolve(r, &names, &existing))
                        .collect::<Result<_, _>>()?,
                    offset: *offset,
                },
                ReferencedCommand::Remove { targets } => ModelCommand::RemoveElements {
                    ids: targets
                        .iter()
                        .map(|r| resolve(r, &names, &existing))
                        .collect::<Result<_, _>>()?,
                },
            });
        }
        if surface_library_changed {
            commands.insert(
                0,
                ModelCommand::SetSurfaces {
                    library: surface_library,
                },
            );
        }
        Ok((commands, names))
    }
}

/// One ordered step of an atomic transaction plus the governance authority it
/// needs: governance toggles may be performed by a lock toggler, geometry needs
/// an unlocked target or an explicit bypass.
/// One ordered step of an atomic element-settings transaction. Governance
/// steps write only `semantic_key`/`manual_lock`/`scope` directly, because the
/// legacy lock guard in `Editor::apply` refuses any UpdateElement on a locked
/// element before validation can even run; geometry steps still go through the
/// full validated UpdateElement path.
enum AtomicStep {
    Governance(Element),
    Geometry(Element),
}
impl AtomicStep {
    fn command(&self) -> ModelCommand {
        ModelCommand::UpdateElement {
            element: match self {
                Self::Governance(element) | Self::Geometry(element) => element.clone(),
            },
        }
    }
    fn governance_only_toggle(&self) -> bool {
        matches!(self, Self::Governance(_))
    }
}
fn permissive_candidate_policy() -> MutationPolicy {
    let mut policy = MutationPolicy::human_default();
    policy.bypass_manual_lock = true;
    policy
}
fn validated_governance(
    update: &ElementGovernanceUpdate,
) -> Result<ElementGovernanceUpdate, ChangeError> {
    let semantic_key = match &update.semantic_key {
        None => None,
        Some(None) => Some(None),
        Some(Some(raw)) => Some(Some(
            crate::governance::validate_semantic_key(raw).map_err(governance_error)?,
        )),
    };
    let scope = match &update.scope {
        None => None,
        Some(None) => Some(None),
        Some(Some(raw)) => Some(Some(
            crate::governance::validate_scope(raw).map_err(governance_error)?,
        )),
    };
    Ok(ElementGovernanceUpdate {
        semantic_key,
        manual_lock: update.manual_lock,
        scope,
    })
}
fn changed_element_ids(before: &Project, after: &Project) -> Vec<u64> {
    let mut ids: Vec<u64> = after
        .elements
        .iter()
        .filter(|element| {
            before
                .elements
                .iter()
                .find(|old| old.id == element.id)
                .is_none_or(|old| old != *element)
        })
        .map(|element| element.id)
        .collect();
    ids.extend(
        before
            .elements
            .iter()
            .filter(|old| !after.elements.iter().any(|element| element.id == old.id))
            .map(|old| old.id),
    );
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl Editor {
    /// Ordered command plan for one atomic element-settings transaction:
    /// unlock, then semantic_key/scope, then geometry, then the new lock.
    /// Read-only; the live project, history and revision stay untouched.
    ///
    /// Do not feed this plan into [`Self::apply_atomic_commands`]: when the
    /// target is manually locked the plan contains geometry steps, and that
    /// entry point refuses them through the governance gate
    /// (`governance.rs` lock check). Commit the plan with
    /// [`Self::apply_element_settings_atomic`], which re-checks every step
    /// against the state it will run on. An unchanged plan is an empty `Vec`
    /// here, while `apply_atomic_commands` reports the same situation as an
    /// `Err` with code `NO_CHANGE`.
    pub fn element_settings_atomic_commands(
        &self,
        element: &Element,
        governance: &ElementGovernanceUpdate,
    ) -> Result<Vec<ModelCommand>, ChangeError> {
        Ok(self
            .plan_element_settings_atomic(element, governance)?
            .into_iter()
            .map(|step| step.command())
            .collect())
    }
    fn plan_element_settings_atomic(
        &self,
        element: &Element,
        governance: &ElementGovernanceUpdate,
    ) -> Result<Vec<AtomicStep>, ChangeError> {
        let governance = validated_governance(governance)?;
        let current = self
            .project
            .elements
            .iter()
            .find(|item| item.id == element.id)
            .cloned()
            .ok_or_else(|| {
                error(
                    "ELEMENT_NOT_FOUND",
                    format!("Element {} no longer exists", element.id),
                )
            })?;
        let mut steps = Vec::new();
        let mut state = current.clone();
        if current.manual_lock && !element.manual_lock {
            state.manual_lock = false;
            steps.push(AtomicStep::Governance(state.clone()));
        }
        let key = match &governance.semantic_key {
            None => state.semantic_key.clone(),
            Some(value) => value.clone(),
        };
        let scope = match &governance.scope {
            None => state.scope.clone(),
            Some(value) => value.clone(),
        };
        if key != state.semantic_key || scope != state.scope {
            state.semantic_key = key;
            state.scope = scope;
            steps.push(AtomicStep::Governance(state.clone()));
        }
        let mut geometry = element.clone();
        geometry.id = current.id;
        geometry.semantic_key = state.semantic_key.clone();
        geometry.scope = state.scope.clone();
        geometry.manual_lock = state.manual_lock;
        if geometry != state {
            state = geometry;
            steps.push(AtomicStep::Geometry(state.clone()));
        }
        if !state.manual_lock && element.manual_lock {
            state.manual_lock = true;
            steps.push(AtomicStep::Governance(state));
        }
        Ok(steps)
    }
    /// Commit unlock -> governance -> geometry -> relock as ONE history entry.
    /// Each step is governance-checked against the state it will run on, the
    /// candidate run validates geometry, and a rejected commit restores the
    /// complete baseline, so a failure never leaves a partial write.
    pub fn apply_element_settings_atomic(
        &mut self,
        element: &Element,
        governance: ElementGovernanceUpdate,
        policy: &MutationPolicy,
    ) -> Result<Vec<u64>, ChangeError> {
        let steps = self.plan_element_settings_atomic(element, &governance)?;
        if steps.is_empty() {
            return Ok(Vec::new());
        }
        let before = self.project.clone();
        let mut candidate = Editor::new(before.clone());
        candidate.set_mutation_policy(permissive_candidate_policy());
        candidate.gsm_creation_context = Some(
            self.gsm_creation_context
                .clone()
                .unwrap_or_else(|| self.project_identity().to_owned()),
        );
        let id = element.id;
        let mut state = before.clone();
        for step in steps {
            crate::governance::check_element_mutation(
                &state,
                id,
                policy,
                step.governance_only_toggle(),
            )
            .map_err(governance_error)?;
            match &step {
                AtomicStep::Governance(next) => {
                    let slot = candidate
                        .project
                        .elements
                        .iter_mut()
                        .find(|item| item.id == id)
                        .ok_or_else(|| {
                            error(
                                "ELEMENT_NOT_FOUND",
                                format!("Element {id} no longer exists"),
                            )
                        })?;
                    *slot = next.clone();
                }
                AtomicStep::Geometry(_) => {
                    candidate
                        .apply(step.command())
                        .map_err(|message| error("VALIDATION_FAILED", message))?;
                }
            }
            state = candidate.project.clone();
        }
        crate::governance::validate_semantic_key_uniqueness(&candidate.project)
            .map_err(governance_error)?;
        let after = candidate.project.clone();
        if after == before {
            return Ok(Vec::new());
        }
        self.project = after;
        if !self.commit_checked(before) {
            let message = std::mem::take(&mut self.status);
            return Err(error("VALIDATION_FAILED", message));
        }
        Ok(vec![id])
    }
    /// Commit an ordered command list as one history entry under the live
    /// governance policy. Any rejected step leaves the project untouched.
    ///
    /// This is not a sink for [`Self::element_settings_atomic_commands`]: that
    /// plan may carry geometry steps for a locked element, and the governance
    /// gate here rejects them instead of chaining the two APIs. Use
    /// [`Self::apply_element_settings_atomic`] for element settings. Zero
    /// change is reported differently as well: an empty batch is an `Err` with
    /// code `NO_CHANGE`, and a batch that produces no model difference is an
    /// `Err` with code `NO_CHANGE`, while the element-settings primitive
    /// returns `Ok(Vec::new())`.
    pub fn apply_atomic_commands(
        &mut self,
        commands: Vec<ModelCommand>,
        policy: &MutationPolicy,
    ) -> Result<Vec<u64>, ChangeError> {
        if commands.is_empty() {
            return Err(error("NO_CHANGE", "Empty command batch"));
        }
        crate::governance::check_commands_governance(&self.project, &commands, policy)
            .map_err(governance_error)?;
        let before = self.project.clone();
        let mut candidate = Editor::new(before.clone());
        candidate.set_mutation_policy(permissive_candidate_policy());
        candidate.gsm_creation_context = Some(
            self.gsm_creation_context
                .clone()
                .unwrap_or_else(|| self.project_identity().to_owned()),
        );
        for command in &commands {
            candidate
                .apply(command.clone())
                .map_err(|message| error("VALIDATION_FAILED", message))?;
        }
        crate::governance::validate_semantic_key_uniqueness(&candidate.project)
            .map_err(governance_error)?;
        let after = candidate.project.clone();
        let changed = changed_element_ids(&before, &after);
        if after == before {
            return Err(error("NO_CHANGE", "Batch has no model difference"));
        }
        self.project = after;
        if !self.commit_checked(before) {
            let message = std::mem::take(&mut self.status);
            return Err(error("VALIDATION_FAILED", message));
        }
        Ok(changed)
    }
}

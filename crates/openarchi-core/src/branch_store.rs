//! Wave 1 (P5.5-B): sharded copy-on-write project headers plus an in-memory
//! concurrent branch sandbox.
//!
//! The persisted [`Project`] model is untouched: a [`ProjectHeader`] is only
//! *reinterpreted* as four independently shared `Arc` domains, and converting
//! back restores every one of the 22 header fields. That keeps project bytes,
//! the `command` undo machinery and every other track unchanged while allowing
//! a fork to cost four reference-count bumps instead of a full deep clone.

use crate::{
    command::ProjectHeader,
    model::{Element, Project},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

/// Identifier of a single project element; identical to [`Element::id`].
pub type ElementId = u64;

/// Revision counter of a sandbox base state. Starts at `0` and increases by one
/// per successful [`BranchSandbox::commit_to_base`].
pub type Revision = u64;

// ---------------------------------------------------------------------------
// Sharded header
// ---------------------------------------------------------------------------

/// Header fields that change with nearly every edit gesture.
#[derive(Clone, Debug, PartialEq)]
pub struct CoreMeta {
    pub schema_version: u32,
    pub name: String,
    pub next_id: u64,
    pub edit_state: crate::editing::EditState,
    pub transfer_settings: crate::transfer::TransferSettings,
}

/// Plan context: stories, site and all spatial helper tables.
#[derive(Clone, Debug, PartialEq)]
pub struct SpatialContext {
    pub stories: Vec<crate::model::Story>,
    pub site: crate::site::SiteContext,
    pub grid_settings: crate::grids::GridSettings,
    pub guide_settings: crate::guides::GuideSettings,
    pub guides: Vec<crate::guides::PersistentGuide>,
    pub layers: crate::layers::LayerDocument,
    pub surfaces: crate::surfaces::SurfaceLibrary,
}

/// Documentation and output definitions.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewsAndOutput {
    pub drawings: crate::drawings::DrawingDocument,
    pub schedules: Vec<crate::schedule::ScheduleDefinition>,
    pub plan_options: crate::view_settings::PlanOptions,
    pub design_options: crate::view_settings::DesignOptions,
}

/// Governance, process evidence and automation bookkeeping.
#[derive(Clone, Debug, PartialEq)]
pub struct GovernanceAndProcess {
    pub gsm_libraries: Vec<crate::gsm::catalog::Registration>,
    pub script_records: Vec<crate::scripting::Record>,
    pub design_process: crate::design_process::Journal,
    pub evidence: crate::evidence::EvidenceRegister,
    pub rules: crate::rules::RuleBook,
    pub program: crate::program::Program,
    pub program_graph: crate::program::ProgramGraph,
    pub design_locks: crate::governance::DesignLockSet,
    pub site_constraints: Option<crate::site::SiteConstraints>,
}

/// Which shard of a [`ShardedHeader`] an operation touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HeaderDomain {
    CoreMeta,
    SpatialContext,
    ViewsAndOutput,
    GovernanceAndProcess,
}

/// The 22 [`ProjectHeader`] fields grouped into four independently shared
/// copy-on-write domains.
#[derive(Clone, Debug, PartialEq)]
pub struct ShardedHeader {
    core: Arc<CoreMeta>,
    spatial: Arc<SpatialContext>,
    views: Arc<ViewsAndOutput>,
    governance: Arc<GovernanceAndProcess>,
}

impl ShardedHeader {
    /// Reinterpret a header without copying any field payload.
    pub fn from_header(header: &ProjectHeader) -> Self {
        Self {
            core: Arc::new(CoreMeta {
                schema_version: header.schema_version,
                name: header.name.clone(),
                next_id: header.next_id,
                edit_state: header.edit_state.clone(),
                transfer_settings: header.transfer_settings.clone(),
            }),
            spatial: Arc::new(SpatialContext {
                stories: header.stories.clone(),
                site: header.site.clone(),
                grid_settings: header.grid_settings.clone(),
                guide_settings: header.guide_settings.clone(),
                guides: header.guides.clone(),
                layers: header.layers.clone(),
                surfaces: header.surfaces.clone(),
            }),
            views: Arc::new(ViewsAndOutput {
                drawings: header.drawings.clone(),
                schedules: header.schedules.clone(),
                plan_options: header.plan_options.clone(),
                design_options: header.design_options.clone(),
            }),
            governance: Arc::new(GovernanceAndProcess {
                gsm_libraries: header.gsm_libraries.clone(),
                script_records: header.script_records.clone(),
                design_process: header.design_process.clone(),
                evidence: header.evidence.clone(),
                rules: header.rules.clone(),
                program: header.program.clone(),
                program_graph: header.program_graph.clone(),
                design_locks: header.design_locks.clone(),
                site_constraints: header.site_constraints.clone(),
            }),
        }
    }

    /// Convenience constructor from a whole project.
    pub fn from_project(project: &Project) -> Self {
        Self::from_header(&ProjectHeader::capture(project))
    }

    /// Restore a plain [`ProjectHeader`] with all 22 fields, byte for byte.
    pub fn to_header(&self) -> ProjectHeader {
        ProjectHeader {
            gsm_libraries: self.governance.gsm_libraries.clone(),
            script_records: self.governance.script_records.clone(),
            design_process: self.governance.design_process.clone(),
            evidence: self.governance.evidence.clone(),
            rules: self.governance.rules.clone(),
            program: self.governance.program.clone(),
            program_graph: self.governance.program_graph.clone(),
            design_locks: self.governance.design_locks.clone(),
            site_constraints: self.governance.site_constraints.clone(),
            site: self.spatial.site.clone(),
            drawings: self.views.drawings.clone(),
            edit_state: self.core.edit_state.clone(),
            schema_version: self.core.schema_version,
            name: self.core.name.clone(),
            next_id: self.core.next_id,
            stories: self.spatial.stories.clone(),
            guides: self.spatial.guides.clone(),
            grid_settings: self.spatial.grid_settings.clone(),
            guide_settings: self.spatial.guide_settings.clone(),
            plan_options: self.views.plan_options.clone(),
            design_options: self.views.design_options.clone(),
            layers: self.spatial.layers.clone(),
            surfaces: self.spatial.surfaces.clone(),
            transfer_settings: self.core.transfer_settings.clone(),
            schedules: self.views.schedules.clone(),
        }
    }

    /// Write the header fields back into a project, leaving `elements`, `trace`
    /// and `job_archive` alone.
    pub fn apply_to_project(&self, project: &mut Project) {
        project
            .gsm_libraries
            .clone_from(&self.governance.gsm_libraries);
        project
            .script_records
            .clone_from(&self.governance.script_records);
        project
            .design_process
            .clone_from(&self.governance.design_process);
        project.evidence.clone_from(&self.governance.evidence);
        project.rules.clone_from(&self.governance.rules);
        project.program.clone_from(&self.governance.program);
        project
            .program_graph
            .clone_from(&self.governance.program_graph);
        project
            .design_locks
            .clone_from(&self.governance.design_locks);
        project
            .site_constraints
            .clone_from(&self.governance.site_constraints);
        project.site.clone_from(&self.spatial.site);
        project.drawings.clone_from(&self.views.drawings);
        project.edit_state.clone_from(&self.core.edit_state);
        project.schema_version = self.core.schema_version;
        project.name.clone_from(&self.core.name);
        project.next_id = self.core.next_id;
        project.stories.clone_from(&self.spatial.stories);
        project.guides.clone_from(&self.spatial.guides);
        project
            .grid_settings
            .clone_from(&self.spatial.grid_settings);
        project
            .guide_settings
            .clone_from(&self.spatial.guide_settings);
        project.plan_options.clone_from(&self.views.plan_options);
        project
            .design_options
            .clone_from(&self.views.design_options);
        project.layers.clone_from(&self.spatial.layers);
        project.surfaces.clone_from(&self.spatial.surfaces);
        project
            .transfer_settings
            .clone_from(&self.core.transfer_settings);
        project.schedules.clone_from(&self.views.schedules);
    }

    pub fn core(&self) -> &Arc<CoreMeta> {
        &self.core
    }

    pub fn spatial(&self) -> &Arc<SpatialContext> {
        &self.spatial
    }

    pub fn views(&self) -> &Arc<ViewsAndOutput> {
        &self.views
    }

    pub fn governance(&self) -> &Arc<GovernanceAndProcess> {
        &self.governance
    }

    /// Copy-on-write access to the core metadata shard.
    pub fn core_mut(&mut self) -> &mut CoreMeta {
        Arc::make_mut(&mut self.core)
    }

    /// Copy-on-write access to the spatial context shard.
    pub fn spatial_mut(&mut self) -> &mut SpatialContext {
        Arc::make_mut(&mut self.spatial)
    }

    /// Copy-on-write access to the views/output shard.
    pub fn views_mut(&mut self) -> &mut ViewsAndOutput {
        Arc::make_mut(&mut self.views)
    }

    /// Copy-on-write access to the governance shard.
    pub fn governance_mut(&mut self) -> &mut GovernanceAndProcess {
        Arc::make_mut(&mut self.governance)
    }

    /// Domains whose value differs from `other`.
    pub fn changed_domains(&self, other: &Self) -> Vec<HeaderDomain> {
        let mut changed = Vec::with_capacity(4);
        if self.core != other.core {
            changed.push(HeaderDomain::CoreMeta);
        }
        if self.spatial != other.spatial {
            changed.push(HeaderDomain::SpatialContext);
        }
        if self.views != other.views {
            changed.push(HeaderDomain::ViewsAndOutput);
        }
        if self.governance != other.governance {
            changed.push(HeaderDomain::GovernanceAndProcess);
        }
        changed
    }

    /// Replace only the domains listed in `domains` with `source`'s shards.
    fn merge_domains_from(&mut self, source: &Self, domains: &[HeaderDomain]) {
        for domain in domains {
            match domain {
                HeaderDomain::CoreMeta => self.core = Arc::clone(&source.core),
                HeaderDomain::SpatialContext => self.spatial = Arc::clone(&source.spatial),
                HeaderDomain::ViewsAndOutput => self.views = Arc::clone(&source.views),
                HeaderDomain::GovernanceAndProcess => {
                    self.governance = Arc::clone(&source.governance);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Branch identity, diffs and errors
// ---------------------------------------------------------------------------

/// Handle of one in-memory branch. Names are labels only; ids stay unique.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BranchId {
    id: u64,
    name: String,
}

impl BranchId {
    pub fn raw(&self) -> u64 {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Reserved handle for the base row of a listing. Real branches start at
    /// raw id `1`, so this can never collide with a stored branch.
    pub fn base() -> Self {
        Self {
            id: 0,
            name: "base".to_owned(),
        }
    }

    pub fn is_base(&self) -> bool {
        self.id == 0
    }
}

/// Deterministic description of everything a branch changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BranchDiff {
    /// Sorted element ids that exist only in the branch.
    pub created: Vec<ElementId>,
    /// Sorted element ids whose value differs from the base.
    pub updated: Vec<ElementId>,
    /// Sorted element ids present in the base but gone from the branch.
    pub removed: Vec<ElementId>,
    /// Header domains whose value differs from the base.
    pub header_domains: Vec<HeaderDomain>,
}

impl BranchDiff {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty()
            && self.updated.is_empty()
            && self.removed.is_empty()
            && self.header_domains.is_empty()
    }

    /// Every element id this branch touched, in deterministic order.
    pub fn touched_elements(&self) -> BTreeSet<ElementId> {
        self.created
            .iter()
            .chain(self.updated.iter())
            .chain(self.removed.iter())
            .copied()
            .collect()
    }
}

/// Listing row for the host branch panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchSummary {
    pub id: BranchId,
    /// Display label; always equal to `id.name()`.
    pub name: String,
    /// Base revision this branch was forked from or last rebased onto.
    pub base_revision: Revision,
    /// True when the caller passed this branch as the active one.
    pub is_active: bool,
    /// Elements created + updated + removed relative to the branch's fork
    /// snapshot. Header-only branches report `0` here.
    pub changed_element_count: usize,
}

/// A branch compared against the *live* base (which may have advanced past the
/// branch's fork revision), plus everything a commit would do right now.
#[derive(Clone, Debug, PartialEq)]
pub struct BranchLiveDiff {
    pub branch: BranchId,
    /// Revision of the base this diff was computed against.
    pub base_revision: Revision,
    /// Revision the branch was forked from or last rebased onto.
    pub fork_revision: Revision,
    /// Sorted element ids that exist only in the branch.
    pub created: Vec<ElementId>,
    /// Sorted element ids whose value differs from the live base.
    pub updated: Vec<ElementId>,
    /// Sorted element ids present in the live base but gone from the branch.
    pub removed: Vec<ElementId>,
    /// Header domains whose value differs from the live base.
    pub header_domains: Vec<HeaderDomain>,
    /// Element ids a newer base revision already changed and this branch also
    /// touches; committing now would overwrite that newer work.
    pub conflict_elements: Vec<ElementId>,
    /// Header domains a newer base revision already changed that this branch
    /// also touches.
    pub conflict_domains: Vec<HeaderDomain>,
    /// Touched elements the live base now marks `manual_lock`. Committing these
    /// would silently replace human-locked geometry, so it is a conflict.
    pub manual_locked_elements: Vec<ElementId>,
    /// Element ids the live base changed after this branch forked.
    pub base_changed_elements: Vec<ElementId>,
}

impl BranchLiveDiff {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty()
            && self.updated.is_empty()
            && self.removed.is_empty()
            && self.header_domains.is_empty()
    }

    /// True when [`BranchSandbox::commit_to_base`] would reject this branch.
    pub fn would_conflict(&self) -> bool {
        !self.conflict_elements.is_empty()
            || !self.conflict_domains.is_empty()
            || !self.manual_locked_elements.is_empty()
    }

    /// The branch-side change set, ignoring live-base drift.
    pub fn branch_diff(&self) -> BranchDiff {
        BranchDiff {
            created: self.created.clone(),
            updated: self.updated.clone(),
            removed: self.removed.clone(),
            header_domains: self.header_domains.clone(),
        }
    }

    /// Concrete operator action for a rejected commit, or `None` when the
    /// branch would be accepted as-is.
    pub fn fix_hint(&self) -> Option<String> {
        if !self.manual_locked_elements.is_empty() {
            return Some(format!(
                "Elements {:?} are manually locked on the base branch; unlock them as a human on the base, or re-apply the edit to different elements",
                self.manual_locked_elements
            ));
        }
        if !self.conflict_elements.is_empty() || !self.conflict_domains.is_empty() {
            return Some(format!(
                "The base advanced to revision {} after this branch forked at {}; switch to the base branch, then re-fork and replay this change (conflicting elements {:?}, domains {:?})",
                self.base_revision,
                self.fork_revision,
                self.conflict_elements,
                self.conflict_domains
            ));
        }
        None
    }
}

/// A commit that would overwrite a concurrent change on the same element or
/// header domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchConflict {
    pub branch: BranchId,
    /// Element ids already changed by a newer base revision.
    pub elements: Vec<ElementId>,
    /// Header domains already changed by a newer base revision.
    pub domains: Vec<HeaderDomain>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchError {
    UnknownBranch(BranchId),
    UnknownElement {
        branch: BranchId,
        element: ElementId,
    },
    /// The sandbox lock was poisoned by a panicking writer.
    Poisoned,
    Conflict(BranchConflict),
}

impl fmt::Display for BranchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownBranch(branch) => {
                write!(f, "unknown branch {} ({})", branch.name, branch.id)
            }
            Self::UnknownElement { branch, element } => write!(
                f,
                "element {element} does not exist in branch {} ({})",
                branch.name, branch.id
            ),
            Self::Poisoned => write!(f, "branch sandbox lock poisoned"),
            Self::Conflict(conflict) => write!(
                f,
                "branch {} ({}) conflicts with base: elements {:?}, domains {:?}",
                conflict.branch.name, conflict.branch.id, conflict.elements, conflict.domains
            ),
        }
    }
}

impl std::error::Error for BranchError {}

/// What a successful commit applied to the base.
#[derive(Clone, Debug, PartialEq)]
pub struct CommitOutcome {
    pub revision: Revision,
    pub created: Vec<ElementId>,
    pub updated: Vec<ElementId>,
    pub removed: Vec<ElementId>,
    pub header_domains: Vec<HeaderDomain>,
}

// ---------------------------------------------------------------------------
// Sandbox internals
// ---------------------------------------------------------------------------

type ElementMap = BTreeMap<ElementId, Arc<Element>>;

/// Rebuild an element map from a live project, reusing every existing `Arc`
/// whose element is unchanged so a sync never deep-copies untouched geometry.
fn rebuild_element_map(previous: &ElementMap, project: &Project) -> (ElementMap, Vec<ElementId>) {
    let mut elements = ElementMap::new();
    let mut order = Vec::with_capacity(project.elements.len());
    for element in &project.elements {
        let arc = match previous.get(&element.id) {
            Some(existing) if existing.as_ref() == element => Arc::clone(existing),
            _ => Arc::new(element.clone()),
        };
        elements.insert(element.id, arc);
        order.push(element.id);
    }
    (elements, order)
}

/// The template only carries data outside the header and element map: trace
/// state and the job archive. Keep those in step without cloning the project
/// unless one of them actually changed.
fn refreshed_template(current: &Arc<Project>, project: &Project) -> Arc<Project> {
    if current.trace == project.trace && current.job_archive == project.job_archive {
        return Arc::clone(current);
    }
    let mut template = (**current).clone();
    template.trace = project.trace.clone();
    template.job_archive = project.job_archive.clone();
    Arc::new(template)
}

fn refresh_template(slot: &RwLock<Arc<Project>>, project: &Project) -> Result<(), BranchError> {
    let mut template = slot.write().map_err(|_| BranchError::Poisoned)?;
    let next = refreshed_template(&*template, project);
    *template = next;
    Ok(())
}

struct Branch {
    /// Snapshot of the base this branch was forked from or last rebased onto.
    /// Kept as shared `Arc`s so a fork never deep-copies base state and a
    /// branch's diff stays stable while other branches commit.
    base_revision: Revision,
    base_header: ShardedHeader,
    base_elements: Arc<ElementMap>,
    header: ShardedHeader,
    elements: Arc<ElementMap>,
    order: Arc<Vec<ElementId>>,
    /// Everything outside the header and element map: trace state and the job
    /// archive. Shared with the fork origin until the branch changes it.
    template: Arc<Project>,
}

impl Branch {
    fn diff_against_snapshot(&self) -> BranchDiff {
        let mut created = Vec::new();
        let mut updated = Vec::new();
        for (id, element) in self.elements.iter() {
            match self.base_elements.get(id) {
                None => created.push(*id),
                Some(base_element) => {
                    if base_element.as_ref() != element.as_ref() {
                        updated.push(*id);
                    }
                }
            }
        }
        let removed: Vec<ElementId> = self
            .base_elements
            .keys()
            .filter(|id| !self.elements.contains_key(id))
            .copied()
            .collect();
        BranchDiff {
            created,
            updated,
            removed,
            header_domains: self.header.changed_domains(&self.base_header),
        }
    }
}

struct RevisionRecord {
    revision: Revision,
    elements: BTreeSet<ElementId>,
    domains: BTreeSet<HeaderDomain>,
}

struct BaseState {
    revision: Revision,
    header: ShardedHeader,
    elements: Arc<ElementMap>,
    order: Arc<Vec<ElementId>>,
    /// Changes applied after construction, used for conflict detection.
    history: Vec<RevisionRecord>,
}

/// In-memory sandbox holding one base project plus any number of isolated
/// copy-on-write branches.
///
/// Forking only clones four header `Arc`s, one element-map `Arc` and one order
/// `Arc`, so N trial branches never deep-copy untouched elements.
pub struct BranchSandbox {
    /// Non-header, non-element project data (trace, job archive) captured once
    /// and refreshed whenever the base is synchronised from a live project.
    template: RwLock<Arc<Project>>,
    base: RwLock<BaseState>,
    branches: RwLock<HashMap<BranchId, Branch>>,
    next_branch: AtomicU64,
}

impl BranchSandbox {
    /// Build a sandbox whose base is `project`. Costs exactly one deep clone.
    pub fn new(project: &Project) -> Self {
        let header = ShardedHeader::from_project(project);
        let elements: ElementMap = project
            .elements
            .iter()
            .map(|element| (element.id, Arc::new(element.clone())))
            .collect();
        let order = project.elements.iter().map(|element| element.id).collect();
        Self {
            template: RwLock::new(Arc::new(project.clone())),
            base: RwLock::new(BaseState {
                revision: 0,
                header,
                elements: Arc::new(elements),
                order: Arc::new(order),
                history: Vec::new(),
            }),
            branches: RwLock::new(HashMap::new()),
            next_branch: AtomicU64::new(1),
        }
    }

    pub fn base_revision(&self) -> Result<Revision, BranchError> {
        let base = self.base.read().map_err(|_| BranchError::Poisoned)?;
        Ok(base.revision)
    }

    pub fn base_header(&self) -> Result<ShardedHeader, BranchError> {
        let base = self.base.read().map_err(|_| BranchError::Poisoned)?;
        Ok(base.header.clone())
    }

    /// Read one element from the base without cloning it.
    pub fn base_element(&self, id: ElementId) -> Result<Option<Arc<Element>>, BranchError> {
        let base = self.base.read().map_err(|_| BranchError::Poisoned)?;
        Ok(base.elements.get(&id).cloned())
    }

    /// Base element count (cheap, no clone).
    pub fn base_element_count(&self) -> Result<usize, BranchError> {
        let base = self.base.read().map_err(|_| BranchError::Poisoned)?;
        Ok(base.elements.len())
    }

    /// Materialise the current base as a plain [`Project`].
    pub fn base_project(&self) -> Result<Project, BranchError> {
        let base = self.base.read().map_err(|_| BranchError::Poisoned)?;
        let template = self.template.read().map_err(|_| BranchError::Poisoned)?;
        let mut project = (**template).clone();
        base.header.apply_to_project(&mut project);
        project.elements = base
            .order
            .iter()
            .filter_map(|id| base.elements.get(id))
            .map(|element| element.as_ref().clone())
            .collect();
        Ok(project)
    }

    /// Explicit name for the base export used by the host branch lifecycle.
    /// Identical to [`Self::base_project`]; kept so call sites read as a pair
    /// with [`Self::materialize_branch`].
    pub fn materialize_base(&self) -> Result<Project, BranchError> {
        self.base_project()
    }

    /// Export one branch as a complete [`Project`] suitable for
    /// `Editor::replace_project_for_branch`. Elements are ordered exactly as the
    /// branch sees them, and non-header/non-element data (trace, job archive)
    /// comes from the branch's own template snapshot.
    pub fn materialize_branch(&self, branch: &BranchId) -> Result<Project, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        let mut project = (*state.template).clone();
        state.header.apply_to_project(&mut project);
        project.elements = state
            .order
            .iter()
            .filter_map(|id| state.elements.get(id))
            .map(|element| element.as_ref().clone())
            .collect();
        Ok(project)
    }

    /// The base as a [`BranchSummary`] row, for a UI that lists base and
    /// branches together. Never inserted into the sandbox map.
    pub fn base_summary(&self, is_active: bool) -> Result<BranchSummary, BranchError> {
        let base = self.base.read().map_err(|_| BranchError::Poisoned)?;
        Ok(BranchSummary {
            id: BranchId::base(),
            name: "base".to_owned(),
            base_revision: base.revision,
            is_active,
            changed_element_count: 0,
        })
    }

    pub fn branch_count(&self) -> Result<usize, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        Ok(branches.len())
    }

    pub fn branch_ids(&self) -> Result<Vec<BranchId>, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let mut ids: Vec<BranchId> = branches.keys().cloned().collect();
        ids.sort();
        Ok(ids)
    }

    /// Fork a lightweight isolated branch. When `source` is `None`, the branch
    /// starts from `base`; when `Some(source_id)`, it starts from that branch
    /// (preserving all elements/furniture while keeping `base_revision` and
    /// `base_elements` anchored to the original base for clean diff/commit).
    /// No element or header payload is copied; only `Arc` reference counts grow.
    pub fn fork_from(
        &self,
        branch_name: &str,
        source: Option<&BranchId>,
    ) -> Result<BranchId, BranchError> {
        let branch = match source {
            None => {
                let base = self.base.read().map_err(|_| BranchError::Poisoned)?;
                let template = self.template.read().map_err(|_| BranchError::Poisoned)?;
                Branch {
                    base_revision: base.revision,
                    base_header: base.header.clone(),
                    base_elements: Arc::clone(&base.elements),
                    header: base.header.clone(),
                    elements: Arc::clone(&base.elements),
                    order: Arc::clone(&base.order),
                    template: Arc::clone(&*template),
                }
            }
            Some(source_id) => {
                let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
                let parent = branches
                    .get(source_id)
                    .ok_or_else(|| BranchError::UnknownBranch(source_id.clone()))?;
                Branch {
                    base_revision: parent.base_revision,
                    base_header: parent.base_header.clone(),
                    base_elements: Arc::clone(&parent.base_elements),
                    header: parent.header.clone(),
                    elements: Arc::clone(&parent.elements),
                    order: Arc::clone(&parent.order),
                    template: Arc::clone(&parent.template),
                }
            }
        };
        let id = BranchId {
            id: self.next_branch.fetch_add(1, Ordering::Relaxed),
            name: branch_name.to_string(),
        };
        let mut branches = self.branches.write().map_err(|_| BranchError::Poisoned)?;
        branches.insert(id.clone(), branch);
        Ok(id)
    }

    /// Fork a lightweight isolated branch from `base`. No element or header
    /// payload is copied; only `Arc` reference counts increase.
    pub fn fork(&self, branch_name: &str) -> Result<BranchId, BranchError> {
        self.fork_from(branch_name, None)
    }

    /// Resolve a branch by its display name. Names are labels, so a duplicate
    /// name resolves to the lowest id; pass the [`BranchId`] when identity
    /// matters.
    pub fn find_branch(&self, name: &str) -> Result<Option<BranchId>, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let mut matches: Vec<BranchId> = branches
            .keys()
            .filter(|id| id.name == name)
            .cloned()
            .collect();
        matches.sort();
        Ok(matches.into_iter().next())
    }

    /// Deterministic listing of every branch, sorted by id.
    pub fn list_branches(
        &self,
        active: Option<&BranchId>,
    ) -> Result<Vec<BranchSummary>, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let mut rows: Vec<BranchSummary> = branches
            .iter()
            .map(|(id, state)| {
                let diff = state.diff_against_snapshot();
                BranchSummary {
                    id: id.clone(),
                    name: id.name.clone(),
                    base_revision: state.base_revision,
                    is_active: active.is_some_and(|active| active == id),
                    changed_element_count: diff.created.len()
                        + diff.updated.len()
                        + diff.removed.len(),
                }
            })
            .collect();
        rows.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(rows)
    }

    pub fn header(&self, branch: &BranchId) -> Result<ShardedHeader, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let branch = branches
            .get(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        Ok(branch.header.clone())
    }

    /// Mutate the branch header; untouched shards stay shared via `Arc`.
    pub fn edit_header(
        &self,
        branch: &BranchId,
        edit: impl FnOnce(&mut ShardedHeader),
    ) -> Result<(), BranchError> {
        let mut branches = self.branches.write().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get_mut(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        edit(&mut state.header);
        Ok(())
    }

    pub fn element(
        &self,
        branch: &BranchId,
        id: ElementId,
    ) -> Result<Option<Arc<Element>>, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        Ok(state.elements.get(&id).cloned())
    }

    pub fn element_count(&self, branch: &BranchId) -> Result<usize, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        Ok(state.elements.len())
    }

    /// Insert a new element into a branch. Fails if the id is already used.
    pub fn insert_element(&self, branch: &BranchId, element: Element) -> Result<(), BranchError> {
        let mut branches = self.branches.write().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get_mut(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        if state.elements.contains_key(&element.id) {
            return Err(BranchError::Conflict(BranchConflict {
                branch: branch.clone(),
                elements: vec![element.id],
                domains: Vec::new(),
            }));
        }
        let id = element.id;
        let elements = Arc::make_mut(&mut state.elements);
        elements.insert(id, Arc::new(element));
        Arc::make_mut(&mut state.order).push(id);
        Ok(())
    }

    /// Replace an existing element inside a branch.
    pub fn update_element(&self, branch: &BranchId, element: Element) -> Result<(), BranchError> {
        let mut branches = self.branches.write().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get_mut(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        let id = element.id;
        let elements = Arc::make_mut(&mut state.elements);
        if !elements.contains_key(&id) {
            return Err(BranchError::UnknownElement {
                branch: branch.clone(),
                element: id,
            });
        }
        elements.insert(id, Arc::new(element));
        Ok(())
    }

    /// Remove an element inside a branch.
    pub fn remove_element(&self, branch: &BranchId, id: ElementId) -> Result<(), BranchError> {
        let mut branches = self.branches.write().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get_mut(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        let elements = Arc::make_mut(&mut state.elements);
        if elements.remove(&id).is_none() {
            return Err(BranchError::UnknownElement {
                branch: branch.clone(),
                element: id,
            });
        }
        Arc::make_mut(&mut state.order).retain(|candidate| *candidate != id);
        Ok(())
    }

    /// Deterministic diff of a branch against the current base.
    pub fn diff_against_base(&self, branch: &BranchId) -> Result<BranchDiff, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        Ok(state.diff_against_snapshot())
    }

    /// Diff against the snapshot this branch was forked from or last rebased
    /// onto. This is the *stable* change set of the branch: other branches
    /// committing never rewrites it. [`Self::diff_against_base`] keeps its
    /// historical signature and delegates here.
    pub fn diff_against_fork_snapshot(&self, branch: &BranchId) -> Result<BranchDiff, BranchError> {
        self.diff_against_base(branch)
    }

    /// Diff against the live base, which may be several revisions newer than
    /// the branch's fork snapshot, and report exactly what would conflict if
    /// this branch committed right now.
    ///
    /// `conflict_*` lists come from the base's own revision history (whoever
    /// changed the base after the fork), while `manual_locked_elements` covers
    /// elements the base now marks `manual_lock` — a human veto that no branch
    /// may overwrite.
    pub fn diff_against_live_base(&self, branch: &BranchId) -> Result<BranchLiveDiff, BranchError> {
        let branches = self.branches.read().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        let base = self.base.read().map_err(|_| BranchError::Poisoned)?;

        let mut created = Vec::new();
        let mut updated = Vec::new();
        for (id, element) in state.elements.iter() {
            match base.elements.get(id) {
                None => created.push(*id),
                Some(base_element) => {
                    if base_element.as_ref() != element.as_ref() {
                        updated.push(*id);
                    }
                }
            }
        }
        let removed: Vec<ElementId> = base
            .elements
            .keys()
            .filter(|id| !state.elements.contains_key(id))
            .copied()
            .collect();
        let header_domains = state.header.changed_domains(&base.header);

        let touched: BTreeSet<ElementId> = created
            .iter()
            .chain(updated.iter())
            .chain(removed.iter())
            .copied()
            .collect();
        let mut base_changed = BTreeSet::new();
        let mut base_domains = BTreeSet::new();
        for record in base
            .history
            .iter()
            .filter(|record| record.revision > state.base_revision)
        {
            base_changed.extend(record.elements.iter().copied());
            base_domains.extend(record.domains.iter().copied());
        }
        let conflict_elements: Vec<ElementId> =
            touched.intersection(&base_changed).copied().collect();
        let conflict_domains: Vec<HeaderDomain> = header_domains
            .iter()
            .copied()
            .filter(|domain| base_domains.contains(domain))
            .collect();
        let manual_locked_elements: Vec<ElementId> = touched
            .iter()
            .copied()
            .filter(|id| {
                base.elements
                    .get(id)
                    .is_some_and(|element| element.manual_lock)
            })
            .collect();

        Ok(BranchLiveDiff {
            branch: branch.clone(),
            base_revision: base.revision,
            fork_revision: state.base_revision,
            created,
            updated,
            removed,
            header_domains,
            conflict_elements,
            conflict_domains,
            manual_locked_elements,
            base_changed_elements: base_changed.into_iter().collect(),
        })
    }

    /// Write a complete edited [`Project`] back into one branch's state.
    ///
    /// The host calls this before any switch/commit so arbitrary editor edits
    /// (typed commands, legacy gestures, undo/redo) all land in the sandbox.
    /// Unchanged elements keep their existing `Arc`, so a sync costs one pass
    /// over the id list plus clones for genuinely edited elements.
    pub fn sync_branch_from_project(
        &self,
        branch: &BranchId,
        project: &Project,
    ) -> Result<BranchDiff, BranchError> {
        let mut branches = self.branches.write().map_err(|_| BranchError::Poisoned)?;
        let state = branches
            .get_mut(branch)
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
        let (elements, order) = rebuild_element_map(&state.elements, project);
        state.header = ShardedHeader::from_project(project);
        state.elements = Arc::new(elements);
        state.order = Arc::new(order);
        state.template = refreshed_template(&state.template, project);
        Ok(state.diff_against_snapshot())
    }

    /// Write a complete edited [`Project`] back into the base state.
    ///
    /// Used when the host edits the base branch directly: without this the
    /// sandbox base would stay frozen at sandbox-creation time and branch
    /// conflict detection would miss edits and `manual_lock` vetoes applied
    /// after the fork. Records one [`Revision`] per effective change, so base
    /// revision stays monotonic; a no-op sync returns `None`.
    pub fn sync_base_from_project(
        &self,
        project: &Project,
    ) -> Result<Option<Revision>, BranchError> {
        let mut base = self.base.write().map_err(|_| BranchError::Poisoned)?;
        let new_header = ShardedHeader::from_project(project);
        let domains = new_header.changed_domains(&base.header);
        let (elements, order) = rebuild_element_map(&base.elements, project);
        let mut changed: BTreeSet<ElementId> = BTreeSet::new();
        for element in &project.elements {
            match base.elements.get(&element.id) {
                Some(existing) if existing.as_ref() == element => {}
                _ => {
                    changed.insert(element.id);
                }
            }
        }
        changed.extend(
            base.elements
                .keys()
                .filter(|id| !elements.contains_key(id))
                .copied(),
        );
        if changed.is_empty() && domains.is_empty() && *base.order == order {
            refresh_template(&self.template, project)?;
            return Ok(None);
        }

        let revision = base.revision + 1;
        base.revision = revision;
        base.header = new_header;
        base.elements = Arc::new(elements);
        base.order = Arc::new(order);
        base.history.push(RevisionRecord {
            revision,
            elements: changed,
            domains: domains.iter().copied().collect(),
        });
        refresh_template(&self.template, project)?;
        Ok(Some(revision))
    }

    /// Atomically write a branch back into the base.
    ///
    /// A branch that was forked before another successful commit is rejected
    /// with [`BranchError::Conflict`] when its element ids (or header domains)
    /// overlap what a newer revision already changed. Nothing is written on
    /// conflict, so the base can never be silently overwritten.
    pub fn commit_to_base(&self, branch: &BranchId) -> Result<CommitOutcome, BranchError> {
        let mut base = self.base.write().map_err(|_| BranchError::Poisoned)?;
        let mut branches = self.branches.write().map_err(|_| BranchError::Poisoned)?;
        let (diff, fork_revision, branch_header, branch_elements, branch_order) = {
            let state = branches
                .get(branch)
                .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))?;
            (
                state.diff_against_snapshot(),
                state.base_revision,
                state.header.clone(),
                Arc::clone(&state.elements),
                Arc::clone(&state.order),
            )
        };

        let newer = base
            .history
            .iter()
            .filter(|record| record.revision > fork_revision);
        let mut conflicting_elements = BTreeSet::new();
        let mut conflicting_domains = BTreeSet::new();
        for record in newer {
            conflicting_elements.extend(record.elements.iter().copied());
            conflicting_domains.extend(record.domains.iter().copied());
        }
        let touched = diff.touched_elements();
        let mut element_conflicts: BTreeSet<ElementId> = touched
            .intersection(&conflicting_elements)
            .copied()
            .collect();
        // Human veto: a branch may never replace geometry the live base marks
        // `manual_lock`, even when no other branch touched it.
        element_conflicts.extend(touched.iter().copied().filter(|id| {
            base.elements
                .get(id)
                .is_some_and(|element| element.manual_lock)
        }));
        let element_conflicts: Vec<ElementId> = element_conflicts.into_iter().collect();
        let domain_conflicts: Vec<HeaderDomain> = diff
            .header_domains
            .iter()
            .copied()
            .filter(|domain| conflicting_domains.contains(domain))
            .collect();
        if !element_conflicts.is_empty() || !domain_conflicts.is_empty() {
            return Err(BranchError::Conflict(BranchConflict {
                branch: branch.clone(),
                elements: element_conflicts,
                domains: domain_conflicts,
            }));
        }

        // Build the new base out of locals so a mid-way failure leaves the
        // sandbox untouched.
        let mut new_elements = (*base.elements).clone();
        for id in diff.removed.iter() {
            new_elements.remove(id);
        }
        let mut new_order: Vec<ElementId> = base
            .order
            .iter()
            .filter(|id| !diff.removed.contains(id))
            .copied()
            .collect();
        for id in diff.created.iter().chain(diff.updated.iter()) {
            new_elements.insert(*id, Arc::clone(&branch_elements[id]));
        }
        let mut present: BTreeSet<ElementId> = new_order.iter().copied().collect();
        for id in branch_order.iter() {
            if new_elements.contains_key(id) && present.insert(*id) {
                new_order.push(*id);
            }
        }
        let mut new_header = base.header.clone();
        new_header.merge_domains_from(&branch_header, &diff.header_domains);

        let revision = base.revision + 1;
        let mut changed_elements: BTreeSet<ElementId> = diff.created.iter().copied().collect();
        changed_elements.extend(diff.updated.iter().copied());
        changed_elements.extend(diff.removed.iter().copied());

        base.revision = revision;
        base.header = new_header;
        base.elements = Arc::new(new_elements);
        base.order = Arc::new(new_order);
        base.history.push(RevisionRecord {
            revision,
            elements: changed_elements,
            domains: diff.header_domains.iter().copied().collect(),
        });
        let rebased_elements = Arc::clone(&base.elements);
        let rebased_header = base.header.clone();
        let branches = &mut *branches;
        if let Some(state) = branches.get_mut(branch) {
            state.base_revision = revision;
            state.base_header = rebased_header;
            state.base_elements = rebased_elements;
        }

        Ok(CommitOutcome {
            revision,
            created: diff.created,
            updated: diff.updated,
            removed: diff.removed,
            header_domains: diff.header_domains,
        })
    }

    /// Drop a branch and everything it held.
    pub fn discard(&self, branch: &BranchId) -> Result<(), BranchError> {
        let mut branches = self.branches.write().map_err(|_| BranchError::Poisoned)?;
        branches
            .remove(branch)
            .map(|_| ())
            .ok_or_else(|| BranchError::UnknownBranch(branch.clone()))
    }
}

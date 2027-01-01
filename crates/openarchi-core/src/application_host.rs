//! Application-owned document and the shared model command boundary.
//! The public editor is the temporary LegacyAdapter for existing UI/IPC paths.
use crate::branch_store::{
    BranchDiff, BranchError, BranchId, BranchLiveDiff, BranchSandbox, BranchSummary, HeaderDomain,
    Revision,
};
use crate::{command::ModelCommand, editor::Editor, model::Project, model_service::ChangeReceipt};
use std::fmt;
pub mod worksheet_navigation;
#[cfg(test)]
mod worksheet_navigation_tests;

pub struct DocumentSession {
    pub editor: Editor,
}

pub struct ApplicationHost {
    pub document: DocumentSession,
    /// Interaction state only; excluded from project/save/recovery snapshots.
    pub measurement: crate::measurement::MeasurementSession,
    pub plugins: crate::plugins::Registry,
    /// Read-only admitted definitions; instances remain solely in the document.
    pub gsm_catalogue: crate::gsm::catalog::SharedCatalogue,
    pub object_tool: crate::gsm::tool::Session,
    pub jobs: Option<crate::plugins::jobs::Jobs>,
    pub environment: Option<crate::workbench::environment::EnvironmentService>,
    pub operations: std::rc::Rc<std::cell::RefCell<crate::automation_change::ChangeService>>,
    /// Multi-branch sandbox. `None` until the first [`ApplicationHost::fork_branch`],
    /// so a session that never forks pays no allocation at all and every
    /// existing single-trunk path keeps behaving exactly as before.
    pub branch_sandbox: Option<BranchSandbox>,
    /// Branch whose project is currently loaded inline. `None` means the inline
    /// project is the base branch.
    pub active_branch: Option<BranchId>,
}

/// Which state [`ApplicationHost::switch_branch`] should load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchTarget {
    Base,
    Named(String),
}

impl BranchTarget {
    pub fn named(name: &str) -> Self {
        Self::Named(name.to_owned())
    }
}

/// Structured, actionable branch failure. Conflicts never carry a partially
/// applied base: every rejected operation leaves base and branches untouched.
#[derive(Clone, Debug, PartialEq)]
pub enum BranchHostError {
    /// No branch sandbox exists; fork a branch first.
    NoSandbox,
    InvalidName(String),
    UnknownBranch(String),
    /// The commit was refused. Base and every branch are unchanged.
    Conflict(BranchConflictReport),
    Store(BranchError),
}

/// Exactly what blocked a commit, plus the operator action that unblocks it.
#[derive(Clone, Debug, PartialEq)]
pub struct BranchConflictReport {
    pub branch: String,
    pub base_revision: Revision,
    pub fork_revision: Revision,
    /// Element ids a newer base revision already changed (or the branch would
    /// create twice).
    pub elements: Vec<u64>,
    pub domains: Vec<HeaderDomain>,
    /// Touched elements the base now marks `manual_lock`.
    pub manual_locked: Vec<u64>,
    pub fix_hint: String,
}

impl fmt::Display for BranchHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSandbox => f.write_str("No branch sandbox exists; fork a branch first"),
            Self::InvalidName(name) => write!(f, "Branch name {name:?} is empty"),
            Self::UnknownBranch(name) => write!(f, "Unknown branch {name:?}"),
            Self::Conflict(report) => write!(
                f,
                "Branch {} conflicts with base revision {}: elements {:?}, domains {:?}, manual_lock {:?} [BRANCH_COMMIT_CONFLICT] fix: {}",
                report.branch,
                report.base_revision,
                report.elements,
                report.domains,
                report.manual_locked,
                report.fix_hint
            ),
            Self::Store(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for BranchHostError {}

impl From<BranchError> for BranchHostError {
    fn from(error: BranchError) -> Self {
        Self::Store(error)
    }
}

/// Structured failure returned by [`ApplicationHost::promote_branch_preview`]
/// and [`ApplicationHost::promote_branch_with_undo`].
#[derive(Clone, Debug, PartialEq)]
pub enum PromoteBranchError {
    Host(BranchHostError),
    Governance(crate::governance::GovernanceError),
}

impl From<BranchHostError> for PromoteBranchError {
    fn from(err: BranchHostError) -> Self {
        Self::Host(err)
    }
}

impl From<BranchError> for PromoteBranchError {
    fn from(err: BranchError) -> Self {
        Self::Host(BranchHostError::Store(err))
    }
}

impl From<crate::governance::GovernanceError> for PromoteBranchError {
    fn from(err: crate::governance::GovernanceError) -> Self {
        Self::Governance(err)
    }
}

/// Receipt of an accepted branch commit.
#[derive(Clone, Debug, PartialEq)]
pub struct BranchCommitResult {
    pub branch: BranchId,
    /// Sandbox base revision after the commit (monotonically increasing).
    pub base_revision: Revision,
    /// Inline editor revision after reloading the base project.
    pub editor_revision: u64,
    /// Document session the editor rotated to; automation callers must use it.
    pub document_session: u64,
    pub created: Vec<u64>,
    pub updated: Vec<u64>,
    pub removed: Vec<u64>,
    pub header_domains: Vec<HeaderDomain>,
}

/// An owned snapshot for the existing save/checkpoint worker. No live Editor,
/// task authority, registry or provider handle crosses this boundary.
pub struct ProjectSaveSnapshot {
    project: Project,
    project_id: String,
    job_root: Option<std::path::PathBuf>,
}
impl ProjectSaveSnapshot {
    pub fn collect(mut self) -> Result<Project, String> {
        self.project.job_archive.check_project(&self.project_id)?;
        if let Some(root) = self.job_root {
            self.project.job_archive = crate::plugins::jobs::Jobs::new(root)
                .capture_archive(&self.project_id, &self.project.job_archive)?;
        }
        Ok(self.project)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandContext {
    pub session: u64,
    pub revision: u64,
}

pub enum HostCommand {
    Undo,
    Redo,
    Apply {
        request_id: String,
        commands: Vec<ModelCommand>,
    },
}

impl ApplicationHost {
    /// Document presentation settings share the host boundary, but never enter
    /// geometry Undo/Redo. Confirmed settings guard outstanding operations;
    /// viewport motion alone must not invalidate an editing draft.
    pub fn set_trace_window(
        &mut self,
        context: crate::trace_document::TraceContext,
        mut settings: crate::trace_document::TraceSettings,
        remember: bool,
    ) -> Result<(), String> {
        let mut document = self.document.editor.project.trace.clone();
        let reference = settings.reference;
        if settings.source_identity.is_none() {
            settings.source_identity = crate::trace_document::TraceSourceIdentity::for_reference(
                &self.document.editor.project,
                reference,
            );
        }
        document.set(
            context.view,
            settings,
            context.story,
            context.previous_story,
        )?;
        document.plan_visible = context.plan_visible;
        document.viewport = Some(context.viewport);
        if remember {
            document.remember(reference);
        }
        document.validate()?;
        if self.document.editor.project.trace != document {
            let viewport = document.viewport;
            document.viewport = self.document.editor.project.trace.viewport;
            let settings_changed = self.document.editor.project.trace != document;
            document.viewport = viewport;
            self.document.editor.project.trace = document;
            if settings_changed {
                self.document.editor.revision = self.document.editor.revision.wrapping_add(1);
            }
        }
        Ok(())
    }

    pub fn turn_off_all_trace(&mut self) {
        let changed = self
            .document
            .editor
            .project
            .trace
            .windows
            .iter()
            .any(|w| w.settings.enabled);
        for window in &mut self.document.editor.project.trace.windows {
            window.settings.enabled = false;
        }
        if changed {
            self.document.editor.revision = self.document.editor.revision.wrapping_add(1);
        }
    }

    pub fn apply_trace_visibility_to_all(&mut self, visibility: crate::trace::TraceVisibility) {
        let changed = self
            .document
            .editor
            .project
            .trace
            .windows
            .iter()
            .any(|w| w.settings.visibility != visibility);
        for window in &mut self.document.editor.project.trace.windows {
            window.settings.visibility = visibility;
        }
        if changed {
            self.document.editor.revision = self.document.editor.revision.wrapping_add(1);
        }
    }

    /// Reload only the accepted immutable source blobs. Updating a linked DWG
    /// remains the existing reviewed source-update transaction, never a silent
    /// replacement of project geometry or alignment.
    pub fn rebuild_trace_sources(
        &mut self,
        reference: crate::trace::TraceReference,
    ) -> Result<usize, String> {
        let editor = &mut self.document.editor;
        let selection = reference
            .resolve(&editor.project, editor.story, editor.previous_story)
            .ok_or("Saved Trace Reference is unavailable")?;
        let ids = editor
            .project
            .drawings
            .cad_underlays
            .iter()
            .filter(|u| match selection {
                crate::trace::TraceSelection::Worksheet(id) => u.worksheet == id,
                _ => u.visible_in_plan(None),
            })
            .map(|u| u.source)
            .collect::<std::collections::BTreeSet<_>>();
        let mut failures = Vec::new();
        for source in &mut editor.project.drawings.cad_sources {
            if ids.contains(&source.id)
                && let Err(error) = source.load()
            {
                failures.push(error);
            }
        }
        if failures.is_empty() {
            Ok(ids.len())
        } else {
            Err(format!(
                "Trace source unavailable · {}",
                failures.join("; ")
            ))
        }
    }

    /// Shared coordinate-reference edit: the existing typed option transaction
    /// persists the reference without translating elements or changing the grid.
    pub fn set_user_origin(
        &mut self,
        context: CommandContext,
        origin: Option<crate::model::Point>,
    ) -> Result<Option<ChangeReceipt>, String> {
        let mut plan = self.document.editor.project.plan_options.clone();
        plan.user_origin = origin;
        plan.validate()?;
        self.dispatch(
            context,
            HostCommand::Apply {
                request_id: format!("input-origin-{}-{}", context.session, context.revision),
                commands: vec![ModelCommand::SetOptions {
                    plan: Some(plan),
                    design: None,
                    guide: None,
                    grid: None,
                }],
            },
        )
    }
    /// Presentation mode never grants write authority or changes the document.
    pub fn pause_remote_writes(&self, paused: bool) {
        self.operations.borrow_mut().set_remote_paused(paused);
    }

    /// Creation preferences do not change the model, task authority or Undo.
    /// Future manual creation still uses the existing typed model commands.
    pub fn creation_defaults(&self) -> (f64, f64, String) {
        let e = &self.document.editor;
        (e.concept_mass_height, e.zone_height, e.zone_purpose.clone())
    }
    pub fn apply_creation_presets(
        &mut self,
        presets: &crate::workbench::creation_presets::CreationPresets,
    ) -> Result<(), String> {
        presets.validate()?;
        if self.document.editor.model_input_active() {
            return Err(
                "Finish or cancel the current model interaction before applying settings".into(),
            );
        }
        let e = &mut self.document.editor;
        e.concept_mass_height = f64::from(presets.mass_height_mm) / 1000.;
        e.zone_height = f64::from(presets.zone_height_mm) / 1000.;
        e.zone_purpose = presets.zone_purpose.clone();
        Ok(())
    }
    /// Trusted native/library consent after original task confirmation. Never an RPC grant.
    pub fn authorize_object_task(
        &self,
        context: CommandContext,
        request_id: &str,
    ) -> serde_json::Value {
        if context != self.context() {
            return serde_json::json!({"error":{"code":"CONTEXT_CONFLICT"}});
        }
        self.operations
            .borrow_mut()
            .authorize_object_task(&self.document.editor, request_id)
    }
    pub fn object_task_authorization(&self) -> serde_json::Value {
        self.operations
            .borrow()
            .object_task_authorization(&self.document.editor)
    }
    pub fn configure_environment(
        &mut self,
        directory: &std::path::Path,
        mode: crate::workbench::WorkMode,
    ) -> Result<(), String> {
        if self.environment.is_some() {
            return Err("Work environment host is already configured".into());
        }
        self.environment = Some(crate::workbench::environment::EnvironmentService::open(
            &directory.join("work-environment.json"),
            mode,
        )?);
        Ok(())
    }
    pub fn environment(&self) -> Option<&crate::workbench::environment::EnvironmentService> {
        self.environment.as_ref()
    }
    pub fn project_snapshot_for_save(&self) -> ProjectSaveSnapshot {
        ProjectSaveSnapshot {
            project: self.document.editor.project.clone(),
            project_id: self.document.editor.project_identity().to_owned(),
            job_root: self.jobs.as_ref().map(|jobs| jobs.read_root()),
        }
    }
    pub fn configure_plugins(&mut self, directory: &std::path::Path) -> Result<(), String> {
        // Do not replace workers or storage while jobs may still be running.
        if self.jobs.is_some() {
            return Err("Plugin host is already configured".into());
        }
        self.jobs = Some(crate::plugins::jobs::Jobs::new(
            directory.join("plugin-jobs"),
        ));
        self.plugins = crate::plugins::Registry::open(&directory.join("plugins.json"))?;
        Ok(())
    }
    pub fn start_plugin_job(
        &mut self,
        command: &str,
        request_id: &str,
    ) -> Result<crate::plugins::jobs::Identity, String> {
        self.jobs
            .as_mut()
            .ok_or("Plugin job storage unavailable")?
            .start(&self.plugins, &self.document.editor, command, request_id)
    }
    pub fn start_solar_job(
        &mut self,
        parameters: &crate::plugins::solar::Parameters,
        request_id: &str,
    ) -> Result<crate::plugins::jobs::Identity, String> {
        self.jobs
            .as_mut()
            .ok_or("Plugin job storage unavailable")?
            .start_with_solar(
                &self.plugins,
                &self.document.editor,
                crate::plugins::solar::COMMAND,
                request_id,
                Some(parameters),
            )
    }
    /// Only immutable paths/identity cross to the evidence worker, never Editor.
    pub fn import_plugin_job(
        &self,
        source: std::path::PathBuf,
    ) -> Result<std::thread::JoinHandle<Result<crate::plugins::jobs::Identity, String>>, String>
    {
        let root = self
            .jobs
            .as_ref()
            .ok_or("Plugin job storage unavailable")?
            .read_root();
        let project = self.document.editor.project_identity().to_owned();
        std::thread::Builder::new()
            .name("openarchi-job-evidence-import".into())
            .spawn(move || crate::plugins::jobs::Jobs::new(root).import_record(&project, &source))
            .map_err(|e| e.to_string())
    }
    pub fn set_plugin_enabled(&mut self, id: &str, enabled: bool) -> Result<(), String> {
        self.plugins.set_enabled(id, enabled)?;
        if !enabled {
            if let Some(jobs) = &mut self.jobs {
                jobs.cancel_plugin(id)?;
            }
        }
        Ok(())
    }
    pub fn set_remote_interaction_blocked(&self, blocked: bool) {
        self.operations
            .borrow_mut()
            .set_remote_interaction_blocked(blocked);
    }
    pub fn new(project: Project) -> Self {
        Self {
            measurement: Default::default(),
            plugins: Default::default(),
            gsm_catalogue: Default::default(),
            object_tool: Default::default(),
            jobs: None,
            environment: None,
            operations: std::rc::Rc::new(std::cell::RefCell::new(
                crate::automation_change::ChangeService::new(
                    crate::storage::new_document_identity(),
                    false,
                ),
            )),
            document: DocumentSession {
                editor: Editor::new(project),
            },
            branch_sandbox: None,
            active_branch: None,
        }
    }
    /// Configure before opening a journal; an active operation store cannot
    /// be silently replaced when a transport starts or preferences change.
    pub fn configure_operation_journal(
        &mut self,
        directory: Option<std::path::PathBuf>,
    ) -> Result<(), String> {
        self.operations
            .borrow_mut()
            .configure_journal_directory(directory)
    }
    pub fn operation_target(&self) -> crate::automation::Target {
        self.operations
            .borrow()
            .current_target(&self.document.editor)
    }
    /// Explicit native task or narrowly typed standalone document confirmation;
    /// publication metadata remains independent of an active design task.
    /// Never a remote write grant.
    pub fn confirm_task_prepared(
        &mut self,
        context: CommandContext,
        request_id: &str,
        label: &str,
        prepared: std::rc::Rc<crate::model_service::PreparedChange>,
    ) -> serde_json::Value {
        if context.session != self.context().session || context.revision != prepared.base_revision()
        {
            return serde_json::json!({"error":{"code":"DOCUMENT_CONFLICT"}});
        }
        self.operations.borrow_mut().confirm_native_task(
            &mut self.document.editor,
            request_id,
            label,
            prepared,
        )
    }
    pub fn task_operations(&self) -> serde_json::Value {
        self.operations
            .borrow_mut()
            .task_checkpoint(&self.document.editor)
    }
    pub fn inspect_operation(
        &self,
        original_target: crate::automation::Target,
        request_id: &str,
    ) -> serde_json::Value {
        self.operations.borrow_mut().inspect_current(
            &self.document.editor,
            request_id.into(),
            original_target,
        )
    }
    pub fn context(&self) -> CommandContext {
        CommandContext {
            session: self.document.editor.document_session(),
            revision: self.document.editor.revision,
        }
    }

    /// Shared read-only interaction boundary. A stale/foreign caller cannot
    /// clear another document's measurement or modify its model/history.
    pub fn measure(
        &mut self,
        context: CommandContext,
        action: crate::measurement::MeasurementAction,
    ) -> Result<(), crate::measurement::MeasurementError> {
        if context != self.context() {
            return Err(crate::measurement::MeasurementError::ContextChanged);
        }
        self.measurement
            .synchronize(context.session, context.revision);
        self.measurement.apply(action)
    }
    /// Shared native/agent entry for original-bound edits; the opaque admission
    /// retains the repository lock until the typed transaction has committed.
    pub fn apply_rule_edit(
        &mut self,
        context: CommandContext,
        request_id: &str,
        edit: crate::rules::RuleEdit,
        admission: crate::project_repository::rules::RuleCommitGuard,
    ) -> Result<ChangeReceipt, String> {
        if context != self.context() {
            return Err("Model revision or document session changed".into());
        }
        let prepared = self
            .document
            .editor
            .prepare_rule_change(context.revision, edit, &admission)
            .map_err(|e| e.message)?;
        self.document
            .editor
            .commit_change(request_id, &prepared)
            .map_err(|e| e.message)
    }
    /// Commit exactly the immutable proposal reviewed by a native/agent caller.
    pub fn commit_prepared(
        &mut self,
        context: CommandContext,
        request_id: &str,
        prepared: &crate::model_service::PreparedChange,
    ) -> Result<ChangeReceipt, String> {
        if context.session != self.context().session || context.revision != prepared.base_revision()
        {
            return Err("Document session or proposal context changed".into());
        }
        self.document
            .editor
            .commit_change(request_id, prepared)
            .map_err(|e| e.message)
    }
    pub fn apply_batch_change(
        &mut self,
        context: CommandContext,
        request_id: &str,
        batch: &crate::model_service::BatchChange,
    ) -> Result<ChangeReceipt, String> {
        if context != self.context() {
            return Err("Document context changed".into());
        }
        let candidate = self
            .document
            .editor
            .prepare_batch_change(context.revision, batch)
            .map_err(|e| e.message)?;
        self.document
            .editor
            .commit_change(request_id, &candidate)
            .map_err(|e| e.message)
    }
    pub fn dispatch(
        &mut self,
        context: CommandContext,
        command: HostCommand,
    ) -> Result<Option<ChangeReceipt>, String> {
        if context.session != self.context().session {
            return Err("Document session changed".into());
        }
        if context.revision != self.context().revision {
            return Err("Model revision changed".into());
        }
        match command {
            HostCommand::Undo => {
                if self.document.editor.undo.is_empty() {
                    return Err("Nothing to undo".into());
                }
                self.document.editor.undo();
                Ok(None)
            }
            HostCommand::Redo => {
                if self.document.editor.redo.is_empty() {
                    return Err("Nothing to redo".into());
                }
                self.document.editor.redo();
                Ok(None)
            }
            HostCommand::Apply {
                request_id,
                commands,
            } => {
                let candidate = self
                    .document
                    .editor
                    .prepare_change(context.revision, commands)
                    .map_err(|e| e.message)?;
                self.document
                    .editor
                    .commit_change(&request_id, &candidate)
                    .map(Some)
                    .map_err(|e| e.message)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Multi-branch lifecycle (P7-B)
// ---------------------------------------------------------------------------
//
// Semantics, stated once so every caller agrees:
//
// * The sandbox is created lazily on the first `fork_branch`, from the project
//   currently loaded inline. Until then `branch_sandbox`/`active_branch` are
//   `None` and no branch code runs at all.
// * A fork always branches from the sandbox **base**, never from another
//   branch, and it does **not** switch the host: after `fork_branch` the caller
//   is still on whatever state it was on and must call `switch_branch` to edit
//   the new branch. This keeps `fork_branch` side-effect free on the document.
// * Leaving a branch (switch, commit, discard) first writes the inline project
//   back into the sandbox, so typed commands, legacy gestures and undo/redo all
//   reach the branch without a separate save step.
// * Every load of a different project goes through `replace_project_for_branch`
//   plus an explicit cache purge and a rotated `SessionState`, so derived
//   geometry, previews and automation contexts can never leak across branches.

impl ApplicationHost {
    /// True when the inline project is the base branch (no branch loaded).
    pub fn is_on_base_branch(&self) -> bool {
        self.active_branch.is_none()
    }

    /// Name of the loaded branch, or `None` on base.
    pub fn active_branch_name(&self) -> Option<String> {
        self.active_branch.as_ref().map(|id| id.name().to_owned())
    }

    /// Every branch, sorted by id, with the active one flagged. Empty when no
    /// sandbox exists yet.
    pub fn list_branches(&self) -> Vec<BranchSummary> {
        let Some(sandbox) = self.branch_sandbox.as_ref() else {
            return Vec::new();
        };
        sandbox
            .list_branches(self.active_branch.as_ref())
            .unwrap_or_default()
    }

    /// The base as a listing row (for a panel that shows base plus branches).
    pub fn base_branch_summary(&self) -> Option<BranchSummary> {
        self.branch_sandbox
            .as_ref()
            .and_then(|sandbox| sandbox.base_summary(self.is_on_base_branch()).ok())
    }

    /// Write the inline project back into the sandbox: into the active branch
    /// when one is loaded, otherwise into the base. Returns the branch diff the
    /// sync produced (`None` for base edits, which have no branch diff).
    pub fn sync_active_branch(&mut self) -> Result<Option<BranchDiff>, BranchHostError> {
        let Some(sandbox) = self.branch_sandbox.as_ref() else {
            return Ok(None);
        };
        match self.active_branch.as_ref() {
            Some(branch) => Ok(Some(
                sandbox.sync_branch_from_project(branch, &self.document.editor.project)?,
            )),
            None => {
                sandbox.sync_base_from_project(&self.document.editor.project)?;
                Ok(None)
            }
        }
    }

    /// Discard all in-memory branches and return to an inert single-trunk host.
    /// Used when replacing the open document (New / Open).
    pub fn clear_branches(&mut self) {
        self.branch_sandbox = None;
        self.active_branch = None;
    }

    /// Fork an isolated branch and return `(summary, source_branch)`.
    ///
    /// When `from_branch` is `None`, the fork starts from the **currently active
    /// branch** (or `"base"` when on base), preserving all active-branch edits
    /// and objects. Pass `Some("base")` to always fork from the clean base.
    pub fn fork_branch_from(
        &mut self,
        name: &str,
        from_branch: Option<&str>,
    ) -> Result<(BranchSummary, String), BranchHostError> {
        let label = name.trim();
        if label.is_empty() {
            return Err(BranchHostError::InvalidName(name.to_owned()));
        }
        self.sync_active_branch()?;
        if self.branch_sandbox.is_none() {
            self.branch_sandbox = Some(BranchSandbox::new(&self.document.editor.project));
        }
        let sandbox = self
            .branch_sandbox
            .as_ref()
            .ok_or(BranchHostError::NoSandbox)?;
        let (source_id, source_label) = match from_branch {
            None => match self.active_branch.clone() {
                Some(id) => {
                    let name = id.name().to_owned();
                    (Some(id), name)
                }
                None => (None, "base".to_owned()),
            },
            Some(raw) => {
                let source_name = raw.trim();
                if source_name.is_empty() {
                    return Err(BranchHostError::InvalidName(raw.to_owned()));
                }
                if source_name == "base" {
                    (None, "base".to_owned())
                } else {
                    let id = sandbox
                        .find_branch(source_name)?
                        .ok_or_else(|| BranchHostError::UnknownBranch(source_name.to_owned()))?;
                    (Some(id), source_name.to_owned())
                }
            }
        };
        let id = sandbox.fork_from(label, source_id.as_ref())?;
        let summary = sandbox
            .list_branches(self.active_branch.as_ref())?
            .into_iter()
            .find(|summary| summary.id == id)
            .ok_or_else(|| BranchHostError::UnknownBranch(label.to_owned()))?;
        Ok((summary, source_label))
    }

    /// Fork an isolated branch from the current active branch (or base when on
    /// base) and return its summary. The host stays on its current state; call
    /// [`Self::switch_branch`] to start editing it.
    pub fn fork_branch(&mut self, name: &str) -> Result<BranchSummary, BranchHostError> {
        self.fork_branch_from(name, None)
            .map(|(summary, _)| summary)
    }

    /// Load the base or a named branch inline.
    ///
    /// The branch left behind is synced first, so no edit is lost. Loading
    /// replaces the project, clears undo/redo and selection, purges
    /// `derivation_cache`/`preview_geometry` and rotates the document session.
    pub fn switch_branch(
        &mut self,
        target: BranchTarget,
    ) -> Result<BranchSummary, BranchHostError> {
        let target_id = self.resolve_target(&target)?;
        self.sync_active_branch()?;
        let project = {
            let sandbox = self
                .branch_sandbox
                .as_ref()
                .ok_or(BranchHostError::NoSandbox)?;
            match target_id.as_ref() {
                Some(id) => sandbox.materialize_branch(id)?,
                None => sandbox.materialize_base()?,
            }
        };
        self.load_inline_project(project);
        self.active_branch = target_id;
        match self.active_branch.clone() {
            Some(id) => self
                .list_branches()
                .into_iter()
                .find(|summary| summary.id == id)
                .ok_or_else(|| BranchHostError::UnknownBranch(id.name().to_owned())),
            None => self.base_branch_summary().ok_or(BranchHostError::NoSandbox),
        }
    }

    /// Diff a branch against the live base: created/updated/removed elements,
    /// changed header domains, and exactly what would conflict on commit.
    pub fn diff_branch(&mut self, branch_ref: &str) -> Result<BranchLiveDiff, BranchHostError> {
        self.sync_active_branch()?;
        let sandbox = self
            .branch_sandbox
            .as_ref()
            .ok_or(BranchHostError::NoSandbox)?;
        let id = sandbox
            .find_branch(branch_ref)?
            .ok_or_else(|| BranchHostError::UnknownBranch(branch_ref.to_owned()))?;
        Ok(sandbox.diff_against_live_base(&id)?)
    }

    /// Atomically write a branch into the base.
    ///
    /// The active state is synced first, so committing the branch you are
    /// editing picks up the latest gesture. A rejection (base advanced, or the
    /// target is `manual_lock` on base) returns [`BranchHostError::Conflict`]
    /// with the blocking element ids and a `fix_hint`; base and every branch
    /// stay untouched. On success the base project is reloaded inline, caches
    /// are purged, the editor revision advances and `SessionState` rotates.
    pub fn commit_branch(
        &mut self,
        branch_ref: &str,
    ) -> Result<BranchCommitResult, BranchHostError> {
        let id = {
            let sandbox = self
                .branch_sandbox
                .as_ref()
                .ok_or(BranchHostError::NoSandbox)?;
            sandbox
                .find_branch(branch_ref)?
                .ok_or_else(|| BranchHostError::UnknownBranch(branch_ref.to_owned()))?
        };
        self.sync_active_branch()?;
        let sandbox = self
            .branch_sandbox
            .as_ref()
            .ok_or(BranchHostError::NoSandbox)?;
        let live = sandbox.diff_against_live_base(&id)?;
        if live.would_conflict() {
            return Err(BranchHostError::Conflict(conflict_report(&live)));
        }
        let before_base = sandbox.materialize_base()?;
        let candidate = sandbox.materialize_branch(&id)?;
        if let Err(gov_err) = crate::governance::check_branch_promote_locks(
            &before_base,
            &candidate,
            &live.created,
            &live.updated,
            &live.removed,
        ) {
            let mut elements = live.conflict_elements.clone();
            if let Some(eid) = gov_err.element_id
                && !elements.contains(&eid)
            {
                elements.push(eid);
            }
            elements.sort_unstable();
            return Err(BranchHostError::Conflict(BranchConflictReport {
                branch: live.branch.name().to_owned(),
                base_revision: live.base_revision,
                fork_revision: live.fork_revision,
                elements,
                domains: live.conflict_domains.clone(),
                manual_locked: live.manual_locked_elements.clone(),
                fix_hint: gov_err.message_with_hint(),
            }));
        }
        let outcome = sandbox.commit_to_base(&id)?;
        let project = sandbox.materialize_base()?;
        self.load_inline_project(project);
        self.active_branch = None;
        Ok(BranchCommitResult {
            branch: id,
            base_revision: outcome.revision,
            editor_revision: self.document.editor.revision,
            document_session: self.document.editor.document_session(),
            created: outcome.created,
            updated: outcome.updated,
            removed: outcome.removed,
            header_domains: outcome.header_domains,
        })
    }

    /// Read-only preflight for promoting a branch onto base. Checks base-drift,
    /// element-level `manual_lock`, and human-owned `DesignLockSet` regions.
    pub fn promote_branch_preview(
        &mut self,
        branch_ref: &str,
    ) -> Result<BranchLiveDiff, PromoteBranchError> {
        let id = {
            let sandbox = self
                .branch_sandbox
                .as_ref()
                .ok_or(BranchHostError::NoSandbox)?;
            sandbox
                .find_branch(branch_ref)?
                .ok_or_else(|| BranchHostError::UnknownBranch(branch_ref.to_owned()))?
        };
        self.sync_active_branch()?;
        let sandbox = self
            .branch_sandbox
            .as_ref()
            .ok_or(BranchHostError::NoSandbox)?;
        let live = sandbox.diff_against_live_base(&id)?;
        let before_base = sandbox.materialize_base()?;
        let candidate = sandbox.materialize_branch(&id)?;
        crate::governance::check_branch_promote_locks(
            &before_base,
            &candidate,
            &live.created,
            &live.updated,
            &live.removed,
        )?;
        if live.would_conflict() {
            return Err(PromoteBranchError::Host(BranchHostError::Conflict(
                conflict_report(&live),
            )));
        }
        Ok(live)
    }

    /// Atomically promote a branch onto base with full human-lock enforcement
    /// and a single Undo step back to the pre-promote base state.
    pub fn promote_branch_with_undo(
        &mut self,
        branch_ref: &str,
    ) -> Result<BranchCommitResult, PromoteBranchError> {
        let id = {
            let sandbox = self
                .branch_sandbox
                .as_ref()
                .ok_or(BranchHostError::NoSandbox)?;
            sandbox
                .find_branch(branch_ref)?
                .ok_or_else(|| BranchHostError::UnknownBranch(branch_ref.to_owned()))?
        };
        self.sync_active_branch()?;
        let (before_base, outcome, after_base) = {
            let sandbox = self
                .branch_sandbox
                .as_ref()
                .ok_or(BranchHostError::NoSandbox)?;
            let live = sandbox.diff_against_live_base(&id)?;
            let before_base = sandbox.materialize_base()?;
            let candidate = sandbox.materialize_branch(&id)?;
            crate::governance::check_branch_promote_locks(
                &before_base,
                &candidate,
                &live.created,
                &live.updated,
                &live.removed,
            )?;
            if live.would_conflict() {
                return Err(PromoteBranchError::Host(BranchHostError::Conflict(
                    conflict_report(&live),
                )));
            }
            let outcome = sandbox.commit_to_base(&id)?;
            let after_base = sandbox.materialize_base()?;
            (before_base, outcome, after_base)
        };
        let project_id = self.document.editor.project_identity().to_owned();
        self.document
            .editor
            .apply_promoted_branch(before_base, after_base);
        self.document.editor.model_service = crate::model_service::SessionState::default();
        let _ = self.document.editor.adopt_document_identity(project_id);
        self.measurement = Default::default();
        self.active_branch = None;
        Ok(BranchCommitResult {
            branch: id,
            base_revision: outcome.revision,
            editor_revision: self.document.editor.revision,
            document_session: self.document.editor.document_session(),
            created: outcome.created,
            updated: outcome.updated,
            removed: outcome.removed,
            header_domains: outcome.header_domains,
        })
    }

    /// Drop a branch. Discarding the branch that is currently loaded reloads
    /// the base inline and purges every cache, leaving no residue.
    pub fn discard_branch(&mut self, branch_ref: &str) -> Result<(), BranchHostError> {
        let id = {
            let sandbox = self
                .branch_sandbox
                .as_ref()
                .ok_or(BranchHostError::NoSandbox)?;
            sandbox
                .find_branch(branch_ref)?
                .ok_or_else(|| BranchHostError::UnknownBranch(branch_ref.to_owned()))?
        };
        let was_active = self.active_branch.as_ref() == Some(&id);
        {
            let sandbox = self
                .branch_sandbox
                .as_ref()
                .ok_or(BranchHostError::NoSandbox)?;
            sandbox.discard(&id)?;
        }
        if was_active {
            let sandbox = self
                .branch_sandbox
                .as_ref()
                .ok_or(BranchHostError::NoSandbox)?;
            let project = sandbox.materialize_base()?;
            self.load_inline_project(project);
            self.active_branch = None;
        }
        Ok(())
    }

    fn resolve_target(&self, target: &BranchTarget) -> Result<Option<BranchId>, BranchHostError> {
        match target {
            BranchTarget::Base => Ok(None),
            BranchTarget::Named(name) => {
                let sandbox = self
                    .branch_sandbox
                    .as_ref()
                    .ok_or(BranchHostError::NoSandbox)?;
                sandbox
                    .find_branch(name)?
                    .map(Some)
                    .ok_or_else(|| BranchHostError::UnknownBranch(name.clone()))
            }
        }
    }

    /// Swap the inline project for a branch view. Clears history, selection and
    /// transient interaction state, purges derived caches and rotates the
    /// document session so stale automation targets cannot address the previous
    /// project.
    fn load_inline_project(&mut self, project: Project) {
        let project_id = self.document.editor.project_identity().to_owned();
        self.document.editor.replace_project_for_branch(project);
        self.document.editor.invalidate_derived_caches();
        self.document.editor.model_service = crate::model_service::SessionState::default();
        // Keep the document identity: a branch view is the same document.
        // A rejected adopt leaves the rotated identity in place rather than
        // failing an otherwise valid switch.
        let _ = self.document.editor.adopt_document_identity(project_id);
        self.measurement = Default::default();
    }
}

fn conflict_report(live: &BranchLiveDiff) -> BranchConflictReport {
    let mut elements = live.conflict_elements.clone();
    for id in &live.manual_locked_elements {
        if !elements.contains(id) {
            elements.push(*id);
        }
    }
    elements.sort_unstable();
    BranchConflictReport {
        branch: live.branch.name().to_owned(),
        base_revision: live.base_revision,
        fork_revision: live.fork_revision,
        elements,
        domains: live.conflict_domains.clone(),
        manual_locked: live.manual_locked_elements.clone(),
        fix_hint: live
            .fix_hint()
            .unwrap_or_else(|| "Re-fork from the current base and replay the change".to_owned()),
    }
}

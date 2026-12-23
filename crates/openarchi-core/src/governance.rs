//! Element governance shared by every mutation entry point.
//!
//! The three optional `Element` fields (`semantic_key`, `manual_lock`,
//! `scope`) are authoring metadata, not geometry. This module owns their
//! validation plus the single decision function reused by `Editor::apply`,
//! the model service (`prepare_change`/`commit_change`), batches, controlled
//! script re-runs and undo/redo replay. Keeping the policy in one place means a
//! locked element cannot be edited through an alternate door.

use crate::command::ModelCommand;
use crate::model::{Element, Project};
use std::collections::HashMap;

/// Longest accepted semantic key / scope label, in bytes. The allowed alphabet
/// is ASCII-only, so byte and character counts coincide after validation.
pub const SEMANTIC_KEY_MAX_LEN: usize = 96;

/// Structured, quantitative governance failure. The `code` is stable wire
/// vocabulary; `fix_hint` is a concrete operator action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GovernanceError {
    pub code: &'static str,
    pub message: String,
    pub element_id: Option<u64>,
    pub fix_hint: String,
}

impl GovernanceError {
    pub fn new(
        code: &'static str,
        message: impl Into<String>,
        element_id: Option<u64>,
        fix_hint: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            element_id,
            fix_hint: fix_hint.into(),
        }
    }

    /// Single-line rendering used by the string error channel of `Editor::apply`.
    pub fn message_with_hint(&self) -> String {
        format!("{} [{}] fix: {}", self.message, self.code, self.fix_hint)
    }
}

impl std::fmt::Display for GovernanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message_with_hint())
    }
}

impl std::error::Error for GovernanceError {}

fn invalid_key(message: impl Into<String>) -> GovernanceError {
    GovernanceError::new(
        "SEMANTIC_KEY_INVALID",
        message,
        None,
        "Use 1-96 characters from [A-Za-z0-9_.:/-]; no spaces or empty keys",
    )
}

/// Trim and validate a semantic key. Returns the canonical trimmed form.
pub fn validate_semantic_key(raw: &str) -> Result<String, GovernanceError> {
    let key = raw.trim();
    if key.is_empty() || key.len() > SEMANTIC_KEY_MAX_LEN {
        return Err(invalid_key(format!(
            "Semantic key must contain 1-{SEMANTIC_KEY_MAX_LEN} bytes"
        )));
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_.:/-".contains(&b))
    {
        return Err(invalid_key(
            "Semantic key contains a character outside [A-Za-z0-9_.:/-]",
        ));
    }
    Ok(key.to_owned())
}

/// Trim and validate a governance scope label using the same alphabet as keys.
pub fn validate_scope(raw: &str) -> Result<String, GovernanceError> {
    validate_semantic_key(raw).map_err(|_| {
        GovernanceError::new(
            "SCOPE_INVALID",
            "Scope label must contain 1-96 bytes from [A-Za-z0-9_.:/-]",
            None,
            "Use a short lowercase token such as interior or envelope",
        )
    })
}

/// Find the single element carrying this semantic key, if any.
pub fn find_element_by_semantic_key<'a>(project: &'a Project, key: &str) -> Option<&'a Element> {
    project
        .elements
        .iter()
        .find(|element| element.semantic_key.as_deref() == Some(key))
}

/// Reject two distinct elements sharing one semantic key in the active document.
pub fn validate_semantic_key_uniqueness(project: &Project) -> Result<(), GovernanceError> {
    let mut seen: HashMap<&str, u64> = HashMap::new();
    for element in &project.elements {
        let Some(key) = element.semantic_key.as_deref() else {
            continue;
        };
        if let Some(existing) = seen.insert(key, element.id) {
            return Err(GovernanceError::new(
                "SEMANTIC_KEY_CONFLICT",
                format!(
                    "Semantic key {key:?} is shared by elements {existing} and {}",
                    element.id
                ),
                Some(element.id),
                "Give each element a unique semantic key, or delete the duplicate before saving",
            ));
        }
    }
    Ok(())
}

/// Who is proposing a mutation. Governance permissions depend on this alone;
/// the same code path serves the GUI, automation and scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutationActor {
    Human,
    Agent,
}

/// One caller's mutation permissions. `allowed_scopes = None` means no scope
/// restriction; `Some(list)` confines edits to elements whose scope is listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MutationPolicy {
    pub actor: MutationActor,
    pub allowed_scopes: Option<Vec<String>>,
    pub bypass_manual_lock: bool,
}

impl MutationPolicy {
    /// Interactive human authoring: unrestricted scopes, may toggle locks, but
    /// geometry on a locked element still needs an explicit bypass.
    pub fn human_default() -> Self {
        Self {
            actor: MutationActor::Human,
            allowed_scopes: None,
            bypass_manual_lock: false,
        }
    }

    /// Automation default: manual locks are hard blocks and locks are never
    /// toggled by the agent itself.
    pub fn agent_default() -> Self {
        Self {
            actor: MutationActor::Agent,
            allowed_scopes: None,
            bypass_manual_lock: false,
        }
    }

    pub fn with_allowed_scopes(mut self, scopes: Vec<String>) -> Self {
        self.allowed_scopes = Some(scopes);
        self
    }

    /// True when this policy may change governance metadata on a locked
    /// element, including clearing `manual_lock`.
    pub fn may_toggle_lock(&self) -> bool {
        self.actor == MutationActor::Human || self.bypass_manual_lock
    }
}

impl Default for MutationPolicy {
    fn default() -> Self {
        Self::agent_default()
    }
}

fn scope_violation(element: &Element, allowed: &[String]) -> GovernanceError {
    let current = element
        .scope
        .as_deref()
        .map_or_else(|| "<unscoped>".to_owned(), |s| s.to_owned());
    GovernanceError::new(
        "SCOPE_VIOLATION",
        format!(
            "Element {} is in scope {current:?}, outside the allowed set {allowed:?}",
            element.id
        ),
        Some(element.id),
        format!(
            "Only edit elements whose scope is one of {allowed:?}; assign a scope with the governance setter or widen the policy"
        ),
    )
}

fn manual_locked(element: &Element) -> GovernanceError {
    let key = element
        .semantic_key
        .as_deref()
        .map_or_else(|| "<none>".to_owned(), |k| k.to_owned());
    GovernanceError::new(
        "ELEMENT_MANUAL_LOCKED",
        format!(
            "Element {} (semantic_key {key:?}) is manually locked; a manual_lock target is a hard rejection independent of any write grant",
            element.id
        ),
        Some(element.id),
        format!(
            "Unlock element {} as a human (semantic_key {key:?}), or build/modify a different element instead; re-granting AI write access does not override manual_lock",
            element.id
        ),
    )
}

/// The single mutation decision shared by every entry point.
///
/// * `is_governance_only_toggle` is true when the change touches only
///   `semantic_key`/`manual_lock`/`scope`, never geometry or attributes.
pub fn check_element_mutation(
    project: &Project,
    element_id: u64,
    policy: &MutationPolicy,
    is_governance_only_toggle: bool,
) -> Result<(), GovernanceError> {
    let Some(element) = project
        .elements
        .iter()
        .find(|element| element.id == element_id)
    else {
        return Err(GovernanceError::new(
            "ELEMENT_NOT_FOUND",
            format!("Element {element_id} does not exist in the active document"),
            Some(element_id),
            "Refresh the selection; the element may have been deleted by another commit",
        ));
    };
    if let Some(allowed) = &policy.allowed_scopes {
        let in_scope = element
            .scope
            .as_deref()
            .is_some_and(|scope| allowed.iter().any(|candidate| candidate == scope));
        if !in_scope {
            return Err(scope_violation(element, allowed));
        }
    }
    if element.manual_lock {
        let blocked = if is_governance_only_toggle {
            !policy.may_toggle_lock()
        } else {
            !policy.bypass_manual_lock
        };
        if blocked {
            return Err(manual_locked(element));
        }
    }
    Ok(())
}

/// Element ids a command would mutate, or `None` for commands that do not carry
/// an element guard (whole-document or creation commands).
fn command_targets(project: &Project, command: &ModelCommand) -> Option<Vec<u64>> {
    match command {
        ModelCommand::UpdateElement { element } => Some(vec![element.id]),
        ModelCommand::MoveElements { ids, .. } => Some(ids.clone()),
        ModelCommand::RemoveElements { ids } => Some(ids.clone()),
        ModelCommand::PatchSpatialElement { id, .. } => Some(vec![*id]),
        ModelCommand::SetStoryElevation { story, .. } => Some(
            project
                .elements
                .iter()
                .filter(|element| element.story == *story)
                .map(|element| element.id)
                .collect(),
        ),
        _ => None,
    }
}

/// Apply `check_element_mutation` to every element a command targets.
pub fn check_command_governance(
    project: &Project,
    command: &ModelCommand,
    policy: &MutationPolicy,
) -> Result<(), GovernanceError> {
    let Some(ids) = command_targets(project, command) else {
        return Ok(());
    };
    for id in ids {
        // Missing targets are the command's own no-op/diagnostic concern, not a
        // governance rejection; only existing elements carry lock/scope state.
        if project.elements.iter().any(|element| element.id == id) {
            check_element_mutation(project, id, policy, false)?;
        }
    }
    Ok(())
}

/// Apply `check_element_mutation` to every element targeted by a command batch.
pub fn check_commands_governance(
    project: &Project,
    commands: &[ModelCommand],
    policy: &MutationPolicy,
) -> Result<(), GovernanceError> {
    for command in commands {
        check_command_governance(project, command, policy)?;
    }
    Ok(())
}

/// True when two element states differ only in governance metadata. Undo/redo
/// treats such deltas as safe even for a locked element.
pub fn is_governance_only_change(before: &Element, after: &Element) -> bool {
    let mut stripped_before = before.clone();
    let mut stripped_after = after.clone();
    stripped_before.semantic_key = None;
    stripped_before.manual_lock = false;
    stripped_before.scope = None;
    stripped_after.semantic_key = None;
    stripped_after.manual_lock = false;
    stripped_after.scope = None;
    stripped_before == stripped_after
}

/// Detect whether replaying a delta in one direction would modify or delete an
/// element that is currently manually locked. Returns the first offending id.
pub fn delta_locked_conflict(
    project: &Project,
    edits: &[crate::command::ElementEdit],
    forward: bool,
) -> Option<u64> {
    for edit in edits {
        let Some(current) = project
            .elements
            .iter()
            .find(|element| element.id == edit.id)
        else {
            continue;
        };
        if !current.manual_lock {
            continue;
        }
        let (from, to) = if forward {
            (&edit.before, &edit.after)
        } else {
            (&edit.after, &edit.before)
        };
        match to {
            None => return Some(edit.id),
            Some(target) => {
                if let Some(from_element) = from
                    && from_element != target
                    && !is_governance_only_change(from_element, target)
                {
                    return Some(edit.id);
                }
            }
        }
    }
    None
}

/// Guarded update of one element's governance metadata. Each field is a
/// tri-state patch: `None` leaves it untouched, `Some(None)` clears it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ElementGovernanceUpdate {
    pub semantic_key: Option<Option<String>>,
    pub manual_lock: Option<bool>,
    pub scope: Option<Option<String>>,
}

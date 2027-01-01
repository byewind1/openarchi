//! `oa_manage_design_locks`: inspect or declare design lock boundaries.
//! Human-owned locks (`owner: "human"`) are hard-protected by the Rust kernel:
//! AI may read them or create/remove its own `owner: "agent"` locks only.

use crate::editor::Editor;
use crate::governance::{DesignLock, LockKind, LockOwner, LockTarget, MutationPolicy};
use crate::oadp::{SteeringError, validate_idempotency_key};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockAction {
    List,
    Lock,
    Unlock,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManageDesignLocksParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    pub action: LockAction,
    #[serde(default)]
    pub lock_id: Option<String>,
    #[serde(default)]
    pub kind: Option<LockKind>,
    #[serde(default)]
    pub owner: Option<LockOwner>,
    #[serde(default)]
    pub lock_target: Option<LockTarget>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

pub fn manage_locks(
    editor: &mut Editor,
    params: &ManageDesignLocksParams,
) -> Result<Value, SteeringError> {
    match params.action {
        LockAction::List => {
            let locks: Vec<Value> = editor
                .project
                .design_locks
                .locks
                .iter()
                .map(|l| serde_json::to_value(l).unwrap_or(Value::Null))
                .collect();
            let manual_locked_elements: Vec<Value> = editor
                .project
                .elements
                .iter()
                .filter(|e| e.manual_lock)
                .map(|e| {
                    json!({
                        "element_id": e.id,
                        "semantic_key": e.semantic_key,
                        "name": e.name,
                        "story": e.story,
                    })
                })
                .collect();
            Ok(json!({
                "status": "ok",
                "revision": editor.revision,
                "locks": locks,
                "manual_locked_elements": manual_locked_elements,
            }))
        }
        LockAction::Lock => {
            if !params.dry_run {
                validate_idempotency_key(params.idempotency_key.as_deref())?;
            }
            let lock_id = params
                .lock_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    SteeringError::new(
                        "LOCK_ID_REQUIRED",
                        "action='lock' requires a non-empty lock_id",
                        "Pass a unique lock_id such as 'lock.core_west'",
                    )
                })?
                .to_owned();
            if params.owner == Some(LockOwner::Human) {
                return Err(SteeringError::new(
                    "HUMAN_LOCK_FORBIDDEN",
                    format!("AI cannot create lock {lock_id:?} with owner='human'"),
                    "Omit owner or set owner='agent'; only humans may create human locks",
                )
                .with_constraint("owner must be 'agent' for AI callers")
                .with_lock(lock_id, None));
            }
            let lock_target = params.lock_target.clone().ok_or_else(|| {
                SteeringError::new(
                    "LOCK_TARGET_REQUIRED",
                    "action='lock' requires lock_target (element or region)",
                    "Provide lock_target={type:'element',semantic_key:'...'} or {type:'region',story:0,polygon:[[0,0],[4,0],[4,4],[0,4]]}",
                )
            })?;
            let new_lock = DesignLock {
                lock_id: lock_id.clone(),
                kind: params.kind.unwrap_or(LockKind::HardLock),
                owner: LockOwner::Agent,
                target: lock_target,
                reason: params.reason.clone(),
            };
            let mut next = editor.project.design_locks.clone();
            if let Some(existing) = next.locks.iter().find(|l| l.lock_id == lock_id) {
                if existing.owner == LockOwner::Human {
                    let boundary = match &existing.target {
                        LockTarget::Region { polygon, .. } => Some(polygon.clone()),
                        LockTarget::Element { .. } => None,
                    };
                    return Err(SteeringError::new(
                        "HUMAN_LOCK_IMMUTABLE",
                        format!("Cannot overwrite human-owned lock {lock_id:?}"),
                        "Choose a different lock_id or ask a human to modify their lock",
                    )
                    .with_constraint("human locks are immutable to AI")
                    .with_lock(lock_id, boundary));
                }
                next.locks.retain(|l| l.lock_id != lock_id);
            }
            next.locks.push(new_lock.clone());
            next.validate().map_err(|msg| {
                SteeringError::new(
                    "DESIGN_LOCK_INVALID",
                    msg,
                    "Verify lock_id characters and region polygon has >=3 non-collinear vertices",
                )
            })?;
            let policy = MutationPolicy::agent_default();
            if params.dry_run {
                return Ok(json!({
                    "status": "dry_run",
                    "applied": false,
                    "revision": editor.revision,
                    "lock": new_lock,
                }));
            }
            editor
                .set_design_locks(&policy, next)
                .map_err(SteeringError::from_governance)?;
            Ok(json!({
                "status": "locked",
                "applied": true,
                "revision": editor.revision,
                "idempotency_key": params.idempotency_key,
                "lock": new_lock,
            }))
        }
        LockAction::Unlock => {
            if !params.dry_run {
                validate_idempotency_key(params.idempotency_key.as_deref())?;
            }
            let lock_id = params
                .lock_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    SteeringError::new(
                        "LOCK_ID_REQUIRED",
                        "action='unlock' requires a non-empty lock_id",
                        "Call action='list' first to inspect active lock_ids",
                    )
                })?;
            let Some(existing) = editor
                .project
                .design_locks
                .locks
                .iter()
                .find(|l| l.lock_id == lock_id)
                .cloned()
            else {
                // Also surface a helpful steering error when the caller tries
                // to unlock an element's human `manual_lock` flag by key/id.
                if let Some(el) = editor.project.elements.iter().find(|e| {
                    e.manual_lock
                        && (e.semantic_key.as_deref() == Some(lock_id)
                            || e.id.to_string() == lock_id)
                }) {
                    return Err(SteeringError::new(
                        "HUMAN_LOCK_IMMUTABLE",
                        format!(
                            "Element {} ({:?}) has a human manual_lock; AI cannot unlock it",
                            el.id, el.semantic_key
                        ),
                        "Ask a human to release the manual_lock in the desktop inspector",
                    )
                    .with_constraint("human manual_lock is immutable to AI")
                    .with_entities(vec![format!("element:{}", el.id)])
                    .with_lock(lock_id.to_owned(), None));
                }
                return Err(SteeringError::new(
                    "LOCK_NOT_FOUND",
                    format!("No design lock with lock_id {lock_id:?} exists"),
                    "Call oa_manage_design_locks(action='list') to inspect active locks",
                ));
            };
            if existing.owner == LockOwner::Human {
                let boundary = match &existing.target {
                    LockTarget::Region { polygon, .. } => Some(polygon.clone()),
                    LockTarget::Element { .. } => None,
                };
                return Err(SteeringError::new(
                    "HUMAN_LOCK_IMMUTABLE",
                    format!("AI cannot unlock human-owned lock {lock_id:?}"),
                    "Route geometry outside the avoidance_boundary or ask a human to release the lock",
                )
                .with_constraint("owner='human' locks cannot be unlocked by AI")
                .with_lock(lock_id.to_owned(), boundary));
            }
            let mut next = editor.project.design_locks.clone();
            next.locks.retain(|l| l.lock_id != lock_id);
            let policy = MutationPolicy::agent_default();
            if params.dry_run {
                return Ok(json!({
                    "status": "dry_run",
                    "applied": false,
                    "revision": editor.revision,
                    "would_unlock": lock_id,
                }));
            }
            editor
                .set_design_locks(&policy, next)
                .map_err(SteeringError::from_governance)?;
            Ok(json!({
                "status": "unlocked",
                "applied": true,
                "revision": editor.revision,
                "idempotency_key": params.idempotency_key,
                "lock_id": lock_id,
            }))
        }
    }
}

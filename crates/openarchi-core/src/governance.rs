//! Element governance shared by every mutation entry point.
//!
//! The three optional `Element` fields (`semantic_key`, `manual_lock`,
//! `scope`) are authoring metadata, not geometry. This module owns their
//! validation plus the single decision function reused by `Editor::apply`,
//! the model service (`prepare_change`/`commit_change`), batches, controlled
//! script re-runs and undo/redo replay. Keeping the policy in one place means a
//! locked element cannot be edited through an alternate door.

use crate::command::ModelCommand;
use crate::model::{Element, Point, Project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// Longest accepted semantic key / scope label, in bytes. The allowed alphabet
/// is ASCII-only, so byte and character counts coincide after validation.
pub const SEMANTIC_KEY_MAX_LEN: usize = 96;

/// Structured, quantitative governance failure. The `code` is stable wire
/// vocabulary; `fix_hint` is a concrete operator action.
#[derive(Clone, Debug, PartialEq)]
pub struct GovernanceError {
    pub code: &'static str,
    pub message: String,
    pub element_id: Option<u64>,
    pub fix_hint: String,
    pub lock_id: Option<String>,
    pub avoidance_boundary: Option<Vec<[f64; 2]>>,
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
            lock_id: None,
            avoidance_boundary: None,
        }
    }

    pub fn with_lock(
        mut self,
        lock_id: impl Into<String>,
        avoidance_boundary: Option<Vec<[f64; 2]>>,
    ) -> Self {
        self.lock_id = Some(lock_id.into());
        self.avoidance_boundary = avoidance_boundary;
        self
    }

    /// Single-line rendering used by the string error channel of `Editor::apply`.
    pub fn message_with_hint(&self) -> String {
        match &self.lock_id {
            Some(id) => format!(
                "{} [{}] lock_id={id} fix: {}",
                self.message, self.code, self.fix_hint
            ),
            None => format!("{} [{}] fix: {}", self.message, self.code, self.fix_hint),
        }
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
    if policy.actor == MutationActor::Agent && !policy.bypass_manual_lock {
        check_design_locks_for_element(project, element, None, is_governance_only_toggle)?;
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

/// Apply `check_element_mutation` to every element a command targets, plus
/// region/element/program/lock kernel guards for `project.design_locks`.
pub fn check_command_governance(
    project: &Project,
    command: &ModelCommand,
    policy: &MutationPolicy,
) -> Result<(), GovernanceError> {
    if policy.actor == MutationActor::Agent && !policy.bypass_manual_lock {
        match command {
            ModelCommand::SetDesignLocks { locks } => {
                check_agent_design_lock_change(&project.design_locks, locks)?;
                return Ok(());
            }
            ModelCommand::SetProgramGraph { graph } => {
                check_agent_program_lock_change(
                    &project.design_locks,
                    &project.program_graph,
                    graph,
                )?;
                return Ok(());
            }
            ModelCommand::AddElement { element } => {
                check_design_locks_for_element(project, element, None, false)?;
                return Ok(());
            }
            ModelCommand::AddElements { elements, .. } => {
                for element in elements {
                    check_design_locks_for_element(project, element, None, false)?;
                }
                return Ok(());
            }
            ModelCommand::MoveElements { ids, offset } => {
                for id in ids {
                    if let Some(el) = project.elements.iter().find(|e| e.id == *id) {
                        check_element_mutation(project, *id, policy, false)?;
                        check_design_locks_for_element(project, el, Some(*offset), false)?;
                    }
                }
                return Ok(());
            }
            ModelCommand::UpdateElement { element } => {
                if project.elements.iter().any(|e| e.id == element.id) {
                    check_element_mutation(project, element.id, policy, false)?;
                    check_design_locks_for_element(project, element, None, false)?;
                }
                return Ok(());
            }
            _ => {}
        }
    }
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

// ---------------------------------------------------------------------------
// OADP Phase 1A: persistent human/agent DesignLockSet (INV-07, INV-08).
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LockKind {
    HardLock,
    GeometryLock,
    ProgramLock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LockOwner {
    Human,
    Agent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum LockTarget {
    Element {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        semantic_key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element_id: Option<u64>,
    },
    Region {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        story: Option<u32>,
        polygon: Vec<[f64; 2]>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DesignLock {
    pub lock_id: String,
    pub kind: LockKind,
    pub owner: LockOwner,
    pub target: LockTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DesignLockSet {
    #[serde(default)]
    pub locks: Vec<DesignLock>,
}

impl DesignLockSet {
    pub fn is_empty(&self) -> bool {
        self.locks.is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.locks.len() > 512 {
            return Err("DesignLockSet exceeds 512 locks".into());
        }
        let mut seen = BTreeSet::new();
        for lock in &self.locks {
            let id = validate_semantic_key(&lock.lock_id).map_err(|e| e.message_with_hint())?;
            if !seen.insert(id.clone()) {
                return Err(format!("Duplicate design lock_id {id:?}"));
            }
            if let Some(reason) = &lock.reason
                && reason.len() > 512
            {
                return Err(format!("Design lock {id:?} reason exceeds 512 bytes"));
            }
            match &lock.target {
                LockTarget::Element {
                    semantic_key,
                    element_id,
                } => {
                    if semantic_key.is_none() && element_id.is_none() {
                        return Err(format!(
                            "Design lock {id:?} element target needs semantic_key or element_id"
                        ));
                    }
                    if let Some(key) = semantic_key {
                        validate_semantic_key(key).map_err(|e| e.message_with_hint())?;
                    }
                    if matches!(element_id, Some(0)) {
                        return Err(format!("Design lock {id:?} element_id must be >= 1"));
                    }
                }
                LockTarget::Region { polygon, .. } => {
                    if polygon.len() < 3 || polygon.len() > 128 {
                        return Err(format!(
                            "Design lock {id:?} region polygon must have 3..=128 vertices"
                        ));
                    }
                    if polygon
                        .iter()
                        .any(|p| !p[0].is_finite() || !p[1].is_finite())
                    {
                        return Err(format!(
                            "Design lock {id:?} region polygon contains non-finite coordinates"
                        ));
                    }
                    if polygon_abs_area(polygon) <= 1e-4 {
                        return Err(format!(
                            "Design lock {id:?} region polygon must have positive area"
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

fn polygon_abs_area(poly: &[[f64; 2]]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum.abs()
}

fn make_geo_polygon(ring: &[[f64; 2]]) -> Option<geo::Polygon<f64>> {
    if ring.len() < 3 {
        return None;
    }
    let mut coords: Vec<geo::Coord<f64>> = ring
        .iter()
        .map(|p| geo::Coord { x: p[0], y: p[1] })
        .collect();
    if coords.first() != coords.last() {
        coords.push(coords[0]);
    }
    Some(geo::Polygon::new(geo::LineString::new(coords), vec![]))
}

pub(crate) fn element_xy_bbox(
    project: &Project,
    element: &Element,
    offset: Option<Point>,
) -> Option<[f64; 4]> {
    let (dx, dy) = offset.map_or((0.0, 0.0), |p| (p.x, p.y));
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut push = |x: f64, y: f64| {
        if x.is_finite() && y.is_finite() {
            min_x = min_x.min(x + dx);
            min_y = min_y.min(y + dy);
            max_x = max_x.max(x + dx);
            max_y = max_y.max(y + dy);
        }
    };
    match &element.shape {
        crate::model::Shape::Wall {
            start,
            end,
            thickness,
            ..
        } => {
            let r = 0.5 * thickness.max(0.0);
            push(start.x - r, start.y - r);
            push(start.x + r, start.y + r);
            push(end.x - r, end.y - r);
            push(end.x + r, end.y + r);
        }
        crate::model::Shape::Slab { min, max, .. } => {
            if let Some(contour) = &element.slab_contour {
                for p in &contour.points {
                    push(p.x, p.y);
                }
            } else {
                push(min.x, min.y);
                push(max.x, max.y);
            }
        }
        crate::model::Shape::Zone { spec } => {
            for p in &spec.outline {
                push(p.x, p.y);
            }
        }
        crate::model::Shape::ConceptMass { spec } => {
            for p in &spec.outline {
                push(p.x, p.y);
            }
        }
        crate::model::Shape::Column {
            center, section, ..
        } => {
            let (rx, ry) = match section {
                crate::column::ColumnSection::Rectangular { width, depth } => {
                    (0.5 * width.max(0.05), 0.5 * depth.max(0.05))
                }
                crate::column::ColumnSection::Circular { diameter } => {
                    let r = 0.5 * diameter.max(0.05);
                    (r, r)
                }
            };
            push(center.x - rx, center.y - ry);
            push(center.x + rx, center.y + ry);
        }
        crate::model::Shape::Beam {
            start, end, width, ..
        } => {
            let r = 0.5 * width.max(0.0);
            push(start.x - r, start.y - r);
            push(start.x + r, start.y + r);
            push(end.x - r, end.y - r);
            push(end.x + r, end.y + r);
        }
        crate::model::Shape::Roof { spec } => {
            if let Some(contour) = &spec.contour {
                for p in &contour.outer {
                    push(p.x, p.y);
                }
            } else {
                push(spec.min.x, spec.min.y);
                push(spec.max.x, spec.max.y);
            }
        }
        crate::model::Shape::CurtainWall { spec } => {
            push(spec.start.x, spec.start.y);
            push(spec.end.x, spec.end.y);
        }
        crate::model::Shape::Railing { spec } => {
            push(spec.start.x, spec.start.y);
            push(spec.end.x, spec.end.y);
        }
        crate::model::Shape::Ramp { spec } => {
            let r = 0.5 * spec.width.max(0.0);
            push(spec.start.x - r, spec.start.y - r);
            push(spec.start.x + r, spec.start.y + r);
            push(spec.end.x - r, spec.end.y - r);
            push(spec.end.x + r, spec.end.y + r);
        }
        crate::model::Shape::Stair { spec } => {
            let r = 0.5 * spec.width.max(0.0);
            push(spec.start.x - r, spec.start.y - r);
            push(spec.start.x + r, spec.start.y + r);
            push(spec.end.x - r, spec.end.y - r);
            push(spec.end.x + r, spec.end.y + r);
        }
        crate::model::Shape::Opening {
            host_wall,
            width,
            offset: station,
            ..
        } => {
            if let Some(host) = project.elements.iter().find(|e| e.id == *host_wall)
                && let crate::model::Shape::Wall { start, end, .. } = host.shape
            {
                let vx = end.x - start.x;
                let vy = end.y - start.y;
                let len = (vx * vx + vy * vy).sqrt();
                if len > 1e-6 {
                    let ux = vx / len;
                    let uy = vy / len;
                    let cx = start.x + ux * station;
                    let cy = start.y + uy * station;
                    let half = 0.5 * width.max(0.0);
                    push(cx - ux * half, cy - uy * half);
                    push(cx + ux * half, cy + uy * half);
                }
            }
        }
        crate::model::Shape::GsmObject { spec } => {
            push(spec.position.x, spec.position.y);
        }
        crate::model::Shape::Lamp { spec } => {
            push(spec.position.x, spec.position.y);
        }
        crate::model::Shape::Mesh { spec } => {
            for p in &spec.boundary {
                push(p[0], p[1]);
            }
        }
        crate::model::Shape::Polyline { points, .. } => {
            for p in points {
                push(p.x, p.y);
            }
        }
        crate::model::Shape::Drafting { spec } => {
            if let crate::drafting::DraftingGeometry::GridElement { spec: gspec } = &spec.geometry
                && let Ok(snap) = gspec.snapshot()
            {
                push(snap.bounds[0].x, snap.bounds[0].y);
                push(snap.bounds[1].x, snap.bounds[1].y);
            }
        }
        _ => return None,
    }
    if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite() {
        Some([min_x, min_y, max_x, max_y])
    } else {
        None
    }
}

fn bbox_intersects_polygon(bbox: [f64; 4], polygon: &[[f64; 2]]) -> bool {
    use geo::Intersects;
    let Some(lock_poly) = make_geo_polygon(polygon) else {
        return false;
    };
    let rect = geo::Rect::new(
        geo::Coord {
            x: bbox[0],
            y: bbox[1],
        },
        geo::Coord {
            x: bbox[2].max(bbox[0] + 1e-4),
            y: bbox[3].max(bbox[1] + 1e-4),
        },
    );
    rect.intersects(&lock_poly)
}

fn check_design_locks_with_bbox(
    locks: &DesignLockSet,
    element: &Element,
    bbox: Option<[f64; 4]>,
    is_governance_only_toggle: bool,
) -> Result<(), GovernanceError> {
    if locks.is_empty() {
        return Ok(());
    }
    for lock in &locks.locks {
        if lock.owner != LockOwner::Human {
            continue;
        }
        if lock.kind == LockKind::ProgramLock && !is_governance_only_toggle {
            continue;
        }
        match &lock.target {
            LockTarget::Element {
                semantic_key,
                element_id,
            } => {
                let id_match = element_id.is_some_and(|id| id == element.id);
                let key_match = semantic_key
                    .as_deref()
                    .is_some_and(|k| element.semantic_key.as_deref() == Some(k));
                if id_match || key_match {
                    let msg = format!(
                        "Element {} conflicts with human {:?} lock {:?}",
                        element.id, lock.kind, lock.lock_id
                    );
                    let boundary =
                        bbox.map(|b| vec![[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]);
                    return Err(GovernanceError::new(
                        "DESIGN_LOCK_VIOLATION",
                        msg,
                        Some(element.id),
                        format!(
                            "Leave element {} untouched or ask a human to release lock {:?}",
                            element.id, lock.lock_id
                        ),
                    )
                    .with_lock(lock.lock_id.clone(), boundary));
                }
            }
            LockTarget::Region { story, polygon } => {
                if story.is_some_and(|s| s != element.story) {
                    continue;
                }
                if let Some(el_bbox) = bbox
                    && bbox_intersects_polygon(el_bbox, polygon)
                {
                    return Err(GovernanceError::new(
                        "DESIGN_LOCK_VIOLATION",
                        format!(
                            "Element {} on story {} intersects human {:?} lock region {:?}",
                            element.id, element.story, lock.kind, lock.lock_id
                        ),
                        Some(element.id),
                        format!(
                            "Shift geometry outside the avoidance_boundary of lock {:?}, or ask a human to release it",
                            lock.lock_id
                        ),
                    )
                    .with_lock(lock.lock_id.clone(), Some(polygon.clone())));
                }
            }
        }
    }
    Ok(())
}

fn check_design_locks_for_element(
    project: &Project,
    element: &Element,
    offset: Option<Point>,
    is_governance_only_toggle: bool,
) -> Result<(), GovernanceError> {
    if project.design_locks.is_empty() {
        return Ok(());
    }
    let bbox = element_xy_bbox(project, element, offset);
    check_design_locks_with_bbox(
        &project.design_locks,
        element,
        bbox,
        is_governance_only_toggle,
    )
}

/// Hard-guard branch promotion against both element-level `manual_lock` and
/// human-owned `DesignLockSet` (`owner: "human"`) entries on the live base.
pub fn check_branch_promote_locks(
    base: &Project,
    candidate: &Project,
    created: &[u64],
    updated: &[u64],
    removed: &[u64],
) -> Result<(), GovernanceError> {
    check_agent_design_lock_change(&base.design_locks, &candidate.design_locks)?;
    check_agent_program_lock_change(
        &base.design_locks,
        &base.program_graph,
        &candidate.program_graph,
    )?;
    for &id in updated.iter().chain(removed.iter()) {
        if let Some(base_el) = base.elements.iter().find(|e| e.id == id) {
            let base_bbox = element_xy_bbox(base, base_el, None);
            if base_el.manual_lock {
                let lock_id = base_el
                    .semantic_key
                    .clone()
                    .unwrap_or_else(|| format!("element:{id}"));
                let boundary =
                    base_bbox.map(|b| vec![[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]);
                return Err(manual_locked(base_el).with_lock(lock_id, boundary));
            }
            check_design_locks_with_bbox(&base.design_locks, base_el, base_bbox, false)?;
        }
    }
    for &id in created.iter().chain(updated.iter()) {
        if let Some(cand_el) = candidate.elements.iter().find(|e| e.id == id) {
            let cand_bbox = element_xy_bbox(candidate, cand_el, None);
            check_design_locks_with_bbox(&base.design_locks, cand_el, cand_bbox, false)?;
        }
    }
    Ok(())
}

fn check_agent_design_lock_change(
    current: &DesignLockSet,
    next: &DesignLockSet,
) -> Result<(), GovernanceError> {
    for old_lock in &current.locks {
        if old_lock.owner != LockOwner::Human {
            continue;
        }
        let still_present = next.locks.iter().find(|l| l.lock_id == old_lock.lock_id);
        if still_present != Some(old_lock) {
            let boundary = match &old_lock.target {
                LockTarget::Region { polygon, .. } => Some(polygon.clone()),
                LockTarget::Element { .. } => None,
            };
            return Err(GovernanceError::new(
                "HUMAN_LOCK_IMMUTABLE",
                format!(
                    "AI cannot unlock or modify human-owned lock {:?}",
                    old_lock.lock_id
                ),
                None,
                format!(
                    "Keep lock {:?} intact and route edits outside its target; only a human may modify or release it",
                    old_lock.lock_id
                ),
            )
            .with_lock(old_lock.lock_id.clone(), boundary));
        }
    }
    for new_lock in &next.locks {
        if new_lock.owner == LockOwner::Human
            && !current.locks.iter().any(|l| l.lock_id == new_lock.lock_id)
        {
            let boundary = match &new_lock.target {
                LockTarget::Region { polygon, .. } => Some(polygon.clone()),
                LockTarget::Element { .. } => None,
            };
            return Err(GovernanceError::new(
                "HUMAN_LOCK_FORBIDDEN",
                format!(
                    "AI cannot declare lock {:?} with owner='human'",
                    new_lock.lock_id
                ),
                None,
                "Declare AI-created locks with owner='agent'",
            )
            .with_lock(new_lock.lock_id.clone(), boundary));
        }
    }
    Ok(())
}

fn check_agent_program_lock_change(
    locks: &DesignLockSet,
    current: &crate::program::ProgramGraph,
    next: &crate::program::ProgramGraph,
) -> Result<(), GovernanceError> {
    for lock in &locks.locks {
        if lock.owner != LockOwner::Human || lock.kind != LockKind::ProgramLock {
            continue;
        }
        let LockTarget::Element {
            semantic_key: Some(locked_key),
            ..
        } = &lock.target
        else {
            continue;
        };
        if let Some(old_space) = current.spaces.iter().find(|s| &s.key == locked_key) {
            let new_space = next.spaces.iter().find(|s| &s.key == locked_key);
            let violated = match new_space {
                None => true,
                Some(ns) => {
                    ns.category != old_space.category
                        || (ns.area_target_m2 - old_space.area_target_m2).abs() > 1e-3
                }
            };
            if violated {
                return Err(GovernanceError::new(
                    "DESIGN_LOCK_VIOLATION",
                    format!(
                        "Program space {locked_key:?} is protected by human program_lock {:?}",
                        lock.lock_id
                    ),
                    None,
                    format!(
                        "Preserve {locked_key:?} category ({}) and area_target_m2 ({:.1}m2), or ask a human to release lock {:?}",
                        old_space.category, old_space.area_target_m2, lock.lock_id
                    ),
                )
                .with_lock(lock.lock_id.clone(), None));
            }
        }
    }
    Ok(())
}

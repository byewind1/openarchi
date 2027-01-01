//! `oa_apply_semantic_edit`: semantic selection + batch parameter edits with
//! dry_run/idempotency, single atomic Undo and hard lock rejection.

use crate::editor::Editor;
use crate::governance::{LockKind, LockOwner, LockTarget, MutationPolicy, element_xy_bbox};
use crate::model::{Element, Shape};
use crate::oadp::SteeringError;
use crate::program::StoryScope;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticEditSelector {
    #[serde(default)]
    pub semantic_keys: Vec<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub source_anchors: Vec<String>,
    #[serde(default)]
    pub story: Option<u32>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticEditPatch {
    #[serde(default)]
    pub height_m: Option<f64>,
    #[serde(default)]
    pub thickness_m: Option<f64>,
    #[serde(default)]
    pub bottom_offset_m: Option<f64>,
    #[serde(default)]
    pub purpose: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplySemanticEditParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    pub selector: SemanticEditSelector,
    pub patch: SemanticEditPatch,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

fn normalized_kind(value: &str) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_whitespace() || c == '-' {
                '_'
            } else {
                c
            }
        })
        .collect()
}

fn element_category_matches(element: &Element, selectors: &[String]) -> bool {
    if selectors.is_empty() {
        return true;
    }
    let kind = normalized_kind(element.kind());
    selectors.iter().any(|raw| {
        let wanted = normalized_kind(raw);
        kind == wanted
            || match wanted.as_str() {
                "wall" => kind == "wall",
                "wallstandardcase" => kind == "wall",
                "concept_mass" | "mass" => kind == "concept_mass",
                "space" | "zone" => kind == "zone" || kind == "zone",
                "gsm" | "gsm_object" | "object" => kind == "gsm_object",
                "curtain_wall" | "curtainwall" => kind == "curtain_wall",
                "drafting" | "drafting_primitive" => kind == "drafting_primitive",
                _ => false,
            }
    })
}

fn anchor_matches(element: &Element, anchors: &[String]) -> bool {
    if anchors.is_empty() {
        return true;
    }
    let drafting_anchor = match &element.shape {
        Shape::Drafting { spec } => spec.source_identity.as_deref(),
        _ => None,
    };
    anchors.iter().any(|anchor| {
        element.semantic_key.as_deref() == Some(anchor.as_str())
            || drafting_anchor == Some(anchor.as_str())
            || element.compiled_from.as_ref().is_some_and(|cf| {
                cf.edge_id == *anchor || cf.zone_keys.iter().any(|key| key == anchor)
            })
    })
}

fn select_elements<'a>(
    editor: &'a Editor,
    selector: &SemanticEditSelector,
) -> Result<Vec<&'a Element>, SteeringError> {
    let has_keys = !selector.semantic_keys.is_empty();
    let has_kinds = !selector.kinds.is_empty();
    let has_scopes = !selector.scopes.is_empty();
    let has_anchors = !selector.source_anchors.is_empty();
    if !has_keys && !has_kinds && !has_scopes && !has_anchors && selector.story.is_none() {
        return Err(SteeringError::new(
            "EMPTY_SEMANTIC_SELECTOR",
            "Semantic edit selector is empty; refusing to select the whole model",
            "Provide semantic_keys, kinds, scopes, source_anchors or story to narrow the selection",
        ));
    }
    let story = selector.story;
    if let Some(story_id) = story
        && !editor.project.stories.iter().any(|s| s.id == story_id)
    {
        return Err(SteeringError::new(
            "STORY_NOT_FOUND",
            format!("Story {story_id} does not exist in project"),
            "Provide an existing story id or omit story from the selector",
        ));
    }
    let keys: BTreeSet<&str> = selector.semantic_keys.iter().map(String::as_str).collect();
    let scopes: BTreeSet<&str> = selector.scopes.iter().map(String::as_str).collect();
    Ok(editor
        .project
        .elements
        .iter()
        .filter(|element| {
            if let Some(story_id) = story
                && element.story != story_id
            {
                return false;
            }
            if has_keys
                && !element
                    .semantic_key
                    .as_deref()
                    .is_some_and(|key| keys.contains(key))
            {
                return false;
            }
            if has_scopes
                && !element
                    .scope
                    .as_deref()
                    .is_some_and(|scope| scopes.contains(scope))
            {
                return false;
            }
            if has_kinds && !element_category_matches(element, &selector.kinds) {
                return false;
            }
            if has_anchors && !anchor_matches(element, &selector.source_anchors) {
                return false;
            }
            true
        })
        .collect())
}

fn check_finite(name: &str, value: Option<f64>) -> Result<(), SteeringError> {
    if let Some(v) = value
        && (!v.is_finite() || v.abs() > 100_000.0)
    {
        return Err(SteeringError::new(
            "INVALID_SEMANTIC_PARAMETER",
            format!("patch.{name}={v} must be finite and within +/-100000 m"),
            format!("Pass a finite metre value for patch.{name}"),
        )
        .with_constraint(format!("patch.{name} finite range")));
    }
    Ok(())
}

fn apply_patch(element: &Element, patch: &SemanticEditPatch) -> Result<Element, SteeringError> {
    let mut next = element.clone();
    let fail = |parameter: &str, kind: &str| {
        SteeringError::new(
            "UNSUPPORTED_SEMANTIC_PARAMETER",
            format!(
                "Element {} ({kind}) does not support semantic parameter {parameter:?}",
                element.id
            ),
            format!(
                "Narrow the selector or remove patch.{parameter}; the whole batch is rejected rather than part-applied"
            ),
        )
        .with_constraint("all selected elements must support every requested patch field")
        .with_entities(vec![format!("element:{}", element.id), kind.to_owned()])
    };
    if let Some(height) = patch.height_m {
        match &mut next.shape {
            Shape::Wall { height: h, .. } => *h = height,
            Shape::Column { height: h, .. } => *h = height,
            Shape::Zone { spec } => spec.height = height,
            Shape::CurtainWall { spec } => spec.height = height,
            Shape::Railing { spec } => spec.height = height,
            Shape::ConceptMass { spec } => {
                let bottom = spec.envelope_bottom();
                spec.set_envelope(height, bottom).map_err(|message| {
                    SteeringError::new(
                        "INVALID_SEMANTIC_PARAMETER",
                        message,
                        format!("Choose a valid height_m for concept mass {}", element.id),
                    )
                })?;
            }
            _ => return Err(fail("height_m", element.kind())),
        }
    }
    if let Some(thickness) = patch.thickness_m {
        match &mut next.shape {
            Shape::Wall { thickness: t, .. } | Shape::Slab { thickness: t, .. } => *t = thickness,
            Shape::Roof { spec } => spec.thickness = thickness,
            Shape::Shell { spec } => spec.thickness_m = thickness,
            Shape::Stair { spec } => spec.slab_thickness = thickness,
            Shape::Ramp { spec } => spec.slab_thickness = thickness,
            _ => return Err(fail("thickness_m", element.kind())),
        }
    }
    if let Some(offset) = patch.bottom_offset_m {
        match &mut next.shape {
            Shape::Column { bottom_offset, .. } => *bottom_offset = offset,
            Shape::Zone { spec } => spec.bottom_offset = offset,
            Shape::CurtainWall { spec } => spec.bottom_offset = offset,
            Shape::Railing { spec } => spec.bottom_offset = offset,
            Shape::ConceptMass { spec } => {
                let height = spec.envelope_height();
                spec.set_envelope(height, offset).map_err(|message| {
                    SteeringError::new(
                        "INVALID_SEMANTIC_PARAMETER",
                        message,
                        format!(
                            "Choose a valid bottom_offset_m for concept mass {}",
                            element.id
                        ),
                    )
                })?;
            }
            Shape::Wall { .. } => {
                let settings = next.wall_settings.get_or_insert_with(Default::default);
                settings.geometry.bottom_offset = offset;
                settings.geometry.top_offset = offset;
                settings.validate().map_err(|message| {
                    SteeringError::new(
                        "INVALID_SEMANTIC_PARAMETER",
                        message,
                        format!("Choose a valid bottom_offset_m for wall {}", element.id),
                    )
                })?;
            }
            _ => return Err(fail("bottom_offset_m", element.kind())),
        }
    }
    if let Some(purpose) = &patch.purpose {
        match &mut next.shape {
            Shape::Zone { spec } => spec.purpose = purpose.trim().to_owned(),
            _ => return Err(fail("purpose", element.kind())),
        }
    }
    Ok(next)
}

fn lock_violation(
    lock: &crate::governance::DesignLock,
    element: &Element,
    boundary: Option<Vec<[f64; 2]>>,
) -> SteeringError {
    let owner = match lock.owner {
        LockOwner::Human => "human",
        LockOwner::Agent => "agent",
    };
    SteeringError::new(
        "DESIGN_LOCK_VIOLATION",
        format!(
            "Element {} conflicts with {owner} {:?} lock {:?}",
            element.id, lock.kind, lock.lock_id
        ),
        format!(
            "Exclude element {} from the selector or move geometry outside the avoidance_boundary of lock {:?}",
            element.id, lock.lock_id
        ),
    )
    .with_constraint("governance_lock_policy")
    .with_entities(vec![format!("element:{}", element.id)])
    .with_lock(lock.lock_id.clone(), boundary)
    .with_lock_owner(owner)
}

fn check_semantic_locks(
    project: &crate::model::Project,
    elements: &[&Element],
) -> Result<(), SteeringError> {
    for lock in &project.design_locks.locks {
        if lock.kind == LockKind::ProgramLock {
            continue;
        }
        match &lock.target {
            LockTarget::Element {
                semantic_key,
                element_id,
            } => {
                if let Some(element) = elements.iter().find(|el| {
                    element_id.is_some_and(|id| el.id == id)
                        || semantic_key
                            .as_deref()
                            .is_some_and(|key| el.semantic_key.as_deref() == Some(key))
                }) {
                    let boundary = element_xy_bbox(project, element, None)
                        .map(|b| vec![[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]);
                    return Err(lock_violation(lock, element, boundary));
                }
            }
            LockTarget::Region { story, polygon } => {
                if polygon.len() < 3 {
                    continue;
                }
                let lock_poly = geo::Polygon::new(
                    geo::LineString::new(
                        polygon
                            .iter()
                            .chain(polygon.first())
                            .map(|p| geo::Coord { x: p[0], y: p[1] })
                            .collect(),
                    ),
                    vec![],
                );
                use geo::Intersects;
                for element in elements {
                    if story.is_some_and(|s| s != element.story) {
                        continue;
                    }
                    if let Some(b) = element_xy_bbox(project, element, None) {
                        let rect = geo::Rect::new(
                            geo::Coord { x: b[0], y: b[1] },
                            geo::Coord {
                                x: b[2].max(b[0] + 1e-4),
                                y: b[3].max(b[1] + 1e-4),
                            },
                        );
                        if rect.intersects(&lock_poly) {
                            return Err(lock_violation(lock, element, Some(polygon.clone())));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn apply_semantic_edit(
    editor: &mut Editor,
    params: &ApplySemanticEditParams,
) -> Result<Value, SteeringError> {
    if !params.dry_run {
        crate::oadp::validate_idempotency_key(params.idempotency_key.as_deref())?;
    }
    check_finite("height_m", params.patch.height_m)?;
    check_finite("thickness_m", params.patch.thickness_m)?;
    check_finite("bottom_offset_m", params.patch.bottom_offset_m)?;
    if params.patch.height_m.is_none()
        && params.patch.thickness_m.is_none()
        && params.patch.bottom_offset_m.is_none()
        && params.patch.purpose.is_none()
    {
        return Err(SteeringError::new(
            "EMPTY_SEMANTIC_PATCH",
            "Semantic edit patch is empty",
            "Provide at least one of height_m, thickness_m, bottom_offset_m or purpose",
        ));
    }
    if let Some(purpose) = &params.patch.purpose
        && (purpose.trim().is_empty() || purpose.trim().chars().count() > 256)
    {
        return Err(SteeringError::new(
            "INVALID_SEMANTIC_PARAMETER",
            "patch.purpose must be non-empty and at most 256 characters",
            "Pass a non-empty purpose/name up to 256 characters",
        ));
    }
    let selected = select_elements(editor, &params.selector)?;
    if selected.is_empty() {
        return Err(SteeringError::new(
            "NO_MATCHING_ELEMENTS",
            "Semantic selector matched no existing elements",
            "Inspect element semantic_key, kind, scope and source anchors with query_model or get_context",
        ));
    }
    if selected.len() > 10_000 {
        return Err(SteeringError::new(
            "SEMANTIC_EDIT_TOO_LARGE",
            format!(
                "Semantic selector matched {} elements (limit 10000)",
                selected.len()
            ),
            "Narrow the selector by story/kind/scope/semantic_keys",
        ));
    }
    check_semantic_locks(&editor.project, &selected)?;
    let mut commands = Vec::with_capacity(selected.len());
    let mut matched_ids = Vec::with_capacity(selected.len());
    for element in &selected {
        let updated = apply_patch(element, &params.patch)?;
        if updated != **element {
            matched_ids.push(element.id);
            commands.push(crate::command::ModelCommand::UpdateElement { element: updated });
        }
    }
    if commands.is_empty() {
        return Err(SteeringError::new(
            "NO_CHANGE",
            "Semantic edit produced no model difference",
            "The patch values equal the current element parameters; choose different values",
        ));
    }
    let policy = MutationPolicy::agent_default();
    for command in &commands {
        crate::governance::check_command_governance(&editor.project, command, &policy)
            .map_err(SteeringError::from_governance)?;
    }
    let semantic_input = json!({
        "selector": &params.selector,
        "patch": &params.patch,
    });
    let input_digest = crate::receipt::digest_value(&semantic_input);
    let operations: Vec<Value> = commands
        .iter()
        .map(|command| match command {
            crate::command::ModelCommand::UpdateElement { element } => json!({
                "operation": "update_element",
                "element_id": element.id,
                "properties": crate::receipt::element_property_snapshot(element),
            }),
            _ => json!({"operation": "other"}),
        })
        .collect();
    let fingerprint = crate::receipt::replay_fingerprint(
        &semantic_input,
        &serde_json::to_value(&operations).unwrap_or_default(),
    );
    let prepared = editor
        .prepare_change(editor.revision, commands)
        .map_err(|e| {
            SteeringError::new(
                e.code,
                e.message,
                e.fix_hint
                    .unwrap_or_else(|| "Fix the reported validation error and retry".into()),
            )
        })?;
    let changed_ids = prepared.affected_ids();
    let base_revision = editor.revision;
    let selected_ids: Vec<u64> = selected.iter().map(|e| e.id).collect();
    let selected_count = selected.len();
    drop(selected);
    if params.dry_run {
        return Ok(json!({
            "status": "dry_run",
            "applied": false,
            "revision": base_revision,
            "matched_count": selected_count,
            "matched_ids": selected_ids,
            "changed_ids": changed_ids,
            "completed_ids": matched_ids,
            "patch": {
                "height_m": params.patch.height_m,
                "thickness_m": params.patch.thickness_m,
                "bottom_offset_m": params.patch.bottom_offset_m,
                "purpose": params.patch.purpose,
            },
            "notice": "Preview only; no model, history or revision change. Locks and validation were checked.",
        }));
    }
    let key = params.idempotency_key.as_deref().unwrap_or_default().trim();
    let request_id = format!("oadp-semantic-{key}");
    let before_project = editor.project.clone();
    let receipt = editor.commit_change(&request_id, &prepared).map_err(|e| {
        SteeringError::new(
            e.code,
            e.message,
            e.fix_hint
                .unwrap_or_else(|| "Refresh the target/revision and retry".into()),
        )
    })?;
    let undo_ref = crate::receipt::ReceiptUndoRef::from_command(
        receipt.request_id.clone(),
        receipt.revision_before,
        receipt.revision_after,
    );
    let apply_receipt = crate::receipt::proposal_apply_receipt(
        &before_project,
        &editor.project,
        Some(key.to_owned()),
        input_digest,
        fingerprint,
        undo_ref,
    );
    Ok(json!({
        "status": "updated",
        "applied": true,
        "revision": editor.revision,
        "idempotency_key": params.idempotency_key,
        "matched_count": selected_count,
        "matched_ids": selected_ids,
        "changed_ids": receipt.changed_ids,
        "receipt": apply_receipt,
        "patch": {
            "height_m": params.patch.height_m,
            "thickness_m": params.patch.thickness_m,
            "bottom_offset_m": params.patch.bottom_offset_m,
            "purpose": params.patch.purpose,
        },
    }))
}

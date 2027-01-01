//! `oa_define_program_graph`: validate and persist an architectural `ProgramGraph`
//! inside the authoritative `Project` via a single undoable transaction.

use crate::editor::Editor;
use crate::governance::MutationPolicy;
use crate::oadp::{SteeringError, validate_idempotency_key};
use crate::program::{
    ProgramGraph, ProgramRelation, ProgramSpace, ProgramZoningBudget, StructuralIntent,
};
use crate::site::boundary as site_boundary;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefineProgramGraphParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    #[serde(default)]
    pub spaces: Vec<ProgramSpace>,
    #[serde(default)]
    pub relations: Vec<ProgramRelation>,
    #[serde(default)]
    pub zoning_limits: Option<ProgramZoningBudget>,
    #[serde(default)]
    pub structural_intent: Option<StructuralIntent>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

pub fn apply_program_graph(
    editor: &mut Editor,
    params: &DefineProgramGraphParams,
) -> Result<Value, SteeringError> {
    if !params.dry_run {
        validate_idempotency_key(params.idempotency_key.as_deref())?;
    }
    let graph = ProgramGraph {
        spaces: params.spaces.clone(),
        relations: params.relations.clone(),
        zoning_limits: params.zoning_limits.clone(),
        structural_intent: params.structural_intent.clone(),
    };
    let site_area = site_boundary::area(&editor.project)
        .ok()
        .flatten()
        .filter(|a| a.is_finite() && *a > 0.0);
    let summary = graph
        .validate_consistency(editor.project.stories.len(), site_area)
        .map_err(|err| {
            SteeringError::new(err.code, err.message, err.suggested_fix)
                .with_constraint(err.constraint)
                .with_entities(err.entities)
                .with_measure(err.measured, err.limit)
        })?;

    let policy = MutationPolicy::agent_default();
    let cmd = crate::command::ModelCommand::SetProgramGraph {
        graph: graph.clone(),
    };
    crate::governance::check_command_governance(&editor.project, &cmd, &policy)
        .map_err(SteeringError::from_governance)?;

    if params.dry_run {
        return Ok(json!({
            "status": "dry_run",
            "applied": false,
            "revision": editor.revision,
            "summary": summary,
        }));
    }

    let semantic_input = serde_json::to_value(&params.spaces).unwrap_or(Value::Null);
    let input_value = json!({
        "spaces": semantic_input,
        "relations": serde_json::to_value(&params.relations).unwrap_or(Value::Null),
        "zoning_limits": serde_json::to_value(&params.zoning_limits).unwrap_or(Value::Null),
        "structural_intent": serde_json::to_value(&params.structural_intent).unwrap_or(Value::Null),
        "summary": summary,
    });
    let input_digest = crate::receipt::digest_value(&input_value);
    let fingerprint = crate::receipt::replay_fingerprint(
        &input_value,
        &json!([{"operation": "set_program_graph"}]),
    );
    let before_project = editor.project.clone();
    let before_revision = editor.revision;
    editor
        .set_program_graph(&policy, graph)
        .map_err(SteeringError::from_governance)?;
    let undo_ref =
        crate::receipt::ReceiptUndoRef::recorded_without_id(before_revision, editor.revision);
    let receipt = crate::receipt::proposal_apply_receipt(
        &before_project,
        &editor.project,
        params.idempotency_key.clone(),
        input_digest,
        fingerprint,
        undo_ref,
    );

    Ok(json!({
        "status": "updated",
        "applied": true,
        "revision": editor.revision,
        "idempotency_key": params.idempotency_key,
        "summary": summary,
        "receipt": receipt,
    }))
}

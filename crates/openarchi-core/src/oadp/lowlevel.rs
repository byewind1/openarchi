//! `oa_lowlevel_catalog_exec`: folded two-tier escape hatch over all 66+
//! low-level commands without inflating top-level MCP schema context.
//!
//! * `action: "search_and_describe"` (read-only): filters the command registry
//!   and returns compact schema + 1 short usage example per match.
//! * `action: "execute_batch"` (write): accepts a declarative step array with
//!   `$ref: "step_0.id"` chaining, executes every step on a staged clone under
//!   full `MutationPolicy::agent_default()` + `DesignLockSet` governance, and
//!   commits atomically as one single undoable transaction (or rolls back 100%).

use crate::automation_registry::{self, DiscoveredBatch};
use crate::editor::Editor;
use crate::governance::MutationPolicy;
use crate::oadp::{SteeringError, validate_idempotency_key};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const MAX_SEARCH_LIMIT: usize = 20;
const DEFAULT_SEARCH_LIMIT: usize = 8;
const MAX_BATCH_STEPS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LowlevelAction {
    SearchAndDescribe,
    ExecuteBatch,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LowlevelCreateStep {
    pub command: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub story: u32,
    #[serde(default)]
    pub layer: u32,
    #[serde(default = "default_material")]
    pub material: String,
    #[serde(default)]
    pub semantic_key: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub parameters: Map<String, Value>,
}

fn default_material() -> String {
    "plaster".into()
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LowlevelEditStep {
    pub operation: String,
    #[serde(default)]
    pub parameters: Map<String, Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LowlevelStep {
    #[serde(default)]
    pub step_id: Option<String>,
    #[serde(default)]
    pub create: Option<LowlevelCreateStep>,
    #[serde(default)]
    pub edit: Option<LowlevelEditStep>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LowlevelCatalogExecParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    pub action: LowlevelAction,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub steps: Vec<LowlevelStep>,
    #[serde(default)]
    pub allowed_scopes: Option<Vec<String>>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

fn short_example_for(name: &str) -> Value {
    match name {
        "wall" => json!({
            "create": {
                "command": "wall", "story": 0, "material": "concrete",
                "parameters": {"start": {"x": 0, "y": 0}, "end": {"x": 6, "y": 0}, "thickness": 0.2, "height": 3.0}
            }
        }),
        "opening" => json!({
            "create": {
                "command": "opening", "story": 0, "material": "timber",
                "parameters": {"host": {"$ref": "step_0.id"}, "opening": "door", "width": 1.0, "height": 2.1, "sill": 0.0, "offset": 3.0}
            }
        }),
        "zone" => json!({
            "create": {
                "command": "zone", "story": 0, "material": "plaster",
                "parameters": {"space_name": "Lobby", "purpose": "public", "outline": [{"x":0,"y":0},{"x":6,"y":0},{"x":6,"y":5},{"x":0,"y":5}]}
            }
        }),
        _ => json!({"command": name, "note": "Pass matching fields from parameters_schema"}),
    }
}

fn resolve_ref_token(
    raw: &str,
    outputs: &HashMap<String, u64>,
    as_reference_obj: bool,
) -> Result<Value, SteeringError> {
    let expr = raw.strip_prefix("$ref:").unwrap_or(raw).trim();
    let (step_id, field) = expr.split_once('.').ok_or_else(|| {
        SteeringError::new(
            "INVALID_STEP_REF",
            format!("Invalid $ref expression {raw:?}; expected '<step_id>.id'"),
            "Use {\"$ref\": \"step_0.id\"} or \"$ref:step_0.id\"",
        )
    })?;
    if field != "id" {
        return Err(SteeringError::new(
            "INVALID_STEP_REF",
            format!("Unsupported $ref field {field:?} in {raw:?}; only '.id' is supported"),
            "Reference the created element id via '<step_id>.id'",
        ));
    }
    let Some(&id) = outputs.get(step_id) else {
        return Err(SteeringError::new(
            "UNKNOWN_STEP_REF",
            format!("$ref {raw:?} references unknown or future step {step_id:?}"),
            "Ensure the referenced step appears earlier in steps and creates an element",
        )
        .with_entities(vec![step_id.to_owned()]));
    };
    if as_reference_obj {
        Ok(json!({"kind": "existing", "value": id}))
    } else {
        Ok(json!(id))
    }
}

fn resolve_refs_in_value(
    value: &Value,
    outputs: &HashMap<String, u64>,
    parent_key: Option<&str>,
) -> Result<Value, SteeringError> {
    let ref_key = matches!(parent_key, Some("host" | "target" | "targets"));
    match value {
        Value::String(s) if s.starts_with("$ref:") => resolve_ref_token(s, outputs, ref_key),
        Value::Object(map) if map.len() == 1 && map.contains_key("$ref") => {
            let expr = map.get("$ref").and_then(Value::as_str).ok_or_else(|| {
                SteeringError::new(
                    "INVALID_STEP_REF",
                    "$ref value must be a string such as 'step_0.id'",
                    "Use {\"$ref\": \"step_0.id\"}",
                )
            })?;
            resolve_ref_token(expr, outputs, ref_key)
        }
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), resolve_refs_in_value(v, outputs, Some(k))?);
            }
            Ok(Value::Object(out))
        }
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(resolve_refs_in_value(item, outputs, parent_key)?);
            }
            Ok(Value::Array(out))
        }
        other => Ok(other.clone()),
    }
}

pub fn execute(
    editor: &mut Editor,
    params: &LowlevelCatalogExecParams,
) -> Result<Value, SteeringError> {
    match params.action {
        LowlevelAction::SearchAndDescribe => {
            let limit = params
                .limit
                .unwrap_or(DEFAULT_SEARCH_LIMIT)
                .clamp(1, MAX_SEARCH_LIMIT);
            let q = params.query.as_deref().unwrap_or("").trim().to_lowercase();
            let all = automation_registry::command_names();
            let mut matches = Vec::new();
            for name in all {
                if q.is_empty() || name.to_lowercase().contains(&q) {
                    let desc = automation_registry::describe(name).unwrap_or_else(|| json!({}));
                    matches.push(json!({
                        "name": name,
                        "native_type": automation_registry::COMMANDS.contains(&name),
                        "semantics": desc.get("semantics"),
                        "parameters_schema": desc.get("parameters_schema").or_else(|| desc.get("input_schema")),
                        "example": short_example_for(name),
                    }));
                    if matches.len() >= limit {
                        break;
                    }
                }
            }
            Ok(json!({
                "status": "ok",
                "query": q,
                "count": matches.len(),
                "commands": matches,
            }))
        }
        LowlevelAction::ExecuteBatch => {
            if !params.dry_run {
                validate_idempotency_key(params.idempotency_key.as_deref())?;
            }
            if params.steps.is_empty() || params.steps.len() > MAX_BATCH_STEPS {
                return Err(SteeringError::new(
                    "INVALID_BATCH_SIZE",
                    format!(
                        "steps count {} must be within 1..={MAX_BATCH_STEPS}",
                        params.steps.len()
                    ),
                    "Provide between 1 and 128 declarative steps",
                ));
            }

            let mut policy = MutationPolicy::agent_default();
            if let Some(scopes) = &params.allowed_scopes {
                policy = policy.with_allowed_scopes(scopes.clone());
            }

            // Stage on an isolated clone so ANY failure rolls back 100%.
            let mut staged = Editor::new(editor.project.clone());
            let mut outputs: HashMap<String, u64> = HashMap::new();
            let mut step_receipts: Vec<Value> = Vec::with_capacity(params.steps.len());

            for (idx, step) in params.steps.iter().enumerate() {
                let step_id = step
                    .step_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("step_{idx}"));

                let (is_create, discovered) = match (&step.create, &step.edit) {
                    (Some(c), None) => {
                        let resolved_params = resolve_refs_in_value(
                            &Value::Object(c.parameters.clone()),
                            &outputs,
                            None,
                        )
                        .map_err(|mut e| {
                            e.entities.push(step_id.clone());
                            e
                        })?;
                        let Value::Object(param_map) = resolved_params else {
                            return Err(SteeringError::new(
                                "INVALID_STEP_PARAMETERS",
                                format!("Step {step_id:?} parameters must be a JSON object"),
                                "Pass an object matching parameters_schema",
                            ));
                        };
                        let name = c
                            .name
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("s{idx}_{}", c.command));
                        let raw = json!({
                            "version": 1,
                            "allowed_scopes": params.allowed_scopes,
                            "creates": [{
                                "name": name,
                                "story": c.story,
                                "layer": c.layer,
                                "material": c.material,
                                "semantic_key": c.semantic_key,
                                "scope": c.scope,
                                "manual_lock": false,
                                "geometry": {
                                    "command": c.command,
                                    "parameters": param_map,
                                }
                            }],
                            "edits": []
                        });
                        let batch: DiscoveredBatch =
                            serde_json::from_value(raw).map_err(|err| {
                                SteeringError::new(
                                    "INVALID_STEP_PARAMETERS",
                                    format!("Step {step_id:?} invalid create payload: {err}"),
                                    "Call oa_lowlevel_catalog_exec(action='search_and_describe', query=<command>)",
                                )
                                .with_entities(vec![step_id.clone()])
                            })?;
                        (true, batch)
                    }
                    (None, Some(e)) => {
                        let resolved_params = resolve_refs_in_value(
                            &Value::Object(e.parameters.clone()),
                            &outputs,
                            None,
                        )
                        .map_err(|mut err| {
                            err.entities.push(step_id.clone());
                            err
                        })?;
                        let Value::Object(mut edit_map) = resolved_params else {
                            return Err(SteeringError::new(
                                "INVALID_STEP_PARAMETERS",
                                format!("Step {step_id:?} parameters must be a JSON object"),
                                "Pass an object matching the edit operation schema",
                            ));
                        };
                        edit_map.insert("operation".into(), json!(e.operation));
                        let raw = json!({
                            "version": 1,
                            "allowed_scopes": params.allowed_scopes,
                            "creates": [],
                            "edits": [Value::Object(edit_map)]
                        });
                        let batch: DiscoveredBatch =
                            serde_json::from_value(raw).map_err(|err| {
                                SteeringError::new(
                                    "INVALID_STEP_PARAMETERS",
                                    format!("Step {step_id:?} invalid edit payload: {err}"),
                                    "Call oa_lowlevel_catalog_exec(action='search_and_describe', query=<operation>)",
                                )
                                .with_entities(vec![step_id.clone()])
                            })?;
                        (false, batch)
                    }
                    _ => {
                        return Err(SteeringError::new(
                            "INVALID_STEP",
                            format!("Step {step_id:?} must specify exactly one of 'create' or 'edit'"),
                            "Provide either create:{command,parameters} or edit:{operation,parameters}",
                        )
                        .with_entities(vec![step_id]));
                    }
                };

                let native = discovered.resolve().map_err(|msg| {
                    SteeringError::new(
                        "INVALID_NATIVE_COMMAND",
                        format!("Step {step_id:?} failed: {msg}"),
                        "Inspect parameters via action='search_and_describe' and retry",
                    )
                    .with_entities(vec![step_id.clone()])
                })?;
                let batch = native.lower(&staged).map_err(|msg| {
                    SteeringError::new(
                        "INVALID_NATIVE_COMMAND",
                        format!("Step {step_id:?} lowering failed: {msg}"),
                        "Check referenced IDs, semantic keys, and geometric constraints",
                    )
                    .with_entities(vec![step_id.clone()])
                })?;
                let (commands, _) = staged
                    .resolve_batch_commands(staged.revision, &batch)
                    .map_err(|err| {
                        let hint = err.fix_hint.unwrap_or_else(|| {
                            "Fix the reported parameter error; no earlier steps were applied"
                                .to_owned()
                        });
                        SteeringError::new(
                            err.code,
                            format!("Step {step_id:?} rejected: {}", err.message),
                            hint,
                        )
                        .with_entities(vec![step_id.clone()])
                    })?;
                crate::governance::check_commands_governance(&staged.project, &commands, &policy)
                    .map_err(|gov| {
                    let mut se = SteeringError::from_governance(gov);
                    se.entities.push(step_id.clone());
                    se
                })?;

                let mut created_id: Option<u64> = None;
                for cmd in commands {
                    let ids = staged.apply(cmd).map_err(|msg| {
                        SteeringError::new(
                            "STEP_EXECUTION_FAILED",
                            format!("Step {step_id:?} failed (rolled back entire batch): {msg}"),
                            "Fix the failing step; model state was left unchanged",
                        )
                        .with_entities(vec![step_id.clone()])
                    })?;
                    if is_create && created_id.is_none() {
                        created_id = ids.into_iter().next();
                    }
                }
                if let Some(id) = created_id {
                    outputs.insert(step_id.clone(), id);
                }
                step_receipts.push(json!({
                    "step_id": step_id,
                    "created_id": created_id,
                    "ok": true,
                }));
            }

            if params.dry_run {
                return Ok(json!({
                    "status": "dry_run",
                    "applied": false,
                    "revision": editor.revision,
                    "steps": step_receipts,
                }));
            }

            editor.apply_atomic_project(staged.project).map_err(|msg| {
                SteeringError::new(
                    "BATCH_COMMIT_FAILED",
                    format!("Atomic commit failed (rolled back entire batch): {msg}"),
                    "Inspect the constraint error and retry with valid steps",
                )
            })?;

            Ok(json!({
                "status": "committed",
                "applied": true,
                "revision": editor.revision,
                "idempotency_key": params.idempotency_key,
                "steps": step_receipts,
            }))
        }
    }
}

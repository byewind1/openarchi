//! Read-only shared evaluator boundary for native, CLI and external authoring
//! tools. Inputs refer to an admitted immutable definition, never a new Project.
use super::{Evaluation, instance::Input};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    pub instance: Input,
    #[serde(default)]
    pub section: Section,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_limit")]
    pub limit: usize,
}
fn default_limit() -> usize {
    128
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    #[default]
    Summary,
    Triangles,
    PlanLines,
    ModelLines,
    Hotspots,
}

pub fn response(request: &Request, instance: &super::instance::Instance) -> Result<Value, String> {
    if !(1..=512).contains(&request.limit) {
        return Err("GSM_INVALID_EVALUATION_PAGE".into());
    }
    let result = instance.evaluate()?;
    let input = instance.reference_input();
    let identity = crate::automation_journal::canonical_hash(&input)?;
    let (total, items) = match request.section {
        Section::Summary => {
            if request.offset != 0 {
                return Err("GSM_INVALID_EVALUATION_PAGE".into());
            }
            (0, json!([]))
        }
        Section::Triangles => page(&result.triangles_m, request)?,
        Section::PlanLines => page(&result.plan_lines_m, request)?,
        Section::ModelLines => page(&result.model_lines_m, request)?,
        Section::Hotspots => page(&result.hotspots_m, request)?,
    };
    let end = request.offset.saturating_add(request.limit).min(total);
    Ok(json!({
        "contract_version":1,"target":request.target,"revision":request.expected_revision,
        "read_only":true,"coordinate_space":"definition_local",
        "units":{"length":"m","angle":"degrees"},
        "engine":"openarchi_independent_gdl","engine_rule_version":super::EVALUATOR_RULE_VERSION,"evaluation_input_sha256":identity,
        "definition_id":instance.bundle.identity(),"main_guid":instance.bundle.definition().main_guid,
        "instance":input,"source":instance.bundle.source(),"section":request.section,"items":items,"total":total,
        "next_offset":(end<total).then_some(end),
        "triangle_materials":if matches!(request.section,Section::Triangles){Some(&result.triangle_materials[request.offset..end])}else{None},
        "summary":summary(&result),"warnings":result.warnings,
        "compatibility":if result.warnings.is_empty(){"evaluated"}else{"evaluated_with_limits"},
        "scope":"Immutable request snapshot; does not assert Archicad parity or unchanged live context. Re-read target/revision before preparing a project edit."
    }))
}
fn page<T: Serialize>(values: &[T], request: &Request) -> Result<(usize, Value), String> {
    if request.offset > values.len() {
        return Err("GSM_INVALID_EVALUATION_PAGE".into());
    }
    let end = request
        .offset
        .saturating_add(request.limit)
        .min(values.len());
    Ok((
        values.len(),
        serde_json::to_value(&values[request.offset..end]).map_err(|e| e.to_string())?,
    ))
}
fn summary(result: &Evaluation) -> Value {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in result
        .triangles_m
        .iter()
        .flatten()
        .chain(result.model_lines_m.iter().flatten())
    {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    json!({"triangles":result.triangles_m.len(),"plan_lines":result.plan_lines_m.len(),"model_lines":result.model_lines_m.len(),"hotspots":result.hotspots_m.len(),"bounds_m":[lo,hi],"effective_parameters":result.effective_parameters,"effective_material_bindings":result.effective_material_bindings,"parameter_rules":result.parameter_rules})
}

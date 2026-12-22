//! Typed transport contracts; document edits remain in the shared model service.
use crate::automation::Target;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub target: Target,
    pub expected_revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prepare {
    pub target: Target,
    pub expected_revision: u64,
    pub expected_context_revision: String,
    pub edit: crate::publication::Edit,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Publish {
    pub target: Target,
    pub expected_revision: u64,
    pub set_id: u64,
    /// Existing absolute directory. Each request owns a new immutable subdirectory.
    pub output_dir: std::path::PathBuf,
    pub request_id: String,
    /// Opt-in two-tier architectural dimensions outside an orthogonal plan grid.
    /// Omitted/false keeps the historic byte-identical PDF path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_grid_dimensions: Option<bool>,
    /// Opt-in standard A3 bottom-right title block. Omitted keeps the historic
    /// byte-identical PDF path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_block: Option<crate::publication::TitleBlockMeta>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResultQuery {
    pub target: Target,
    pub output_dir: std::path::PathBuf,
    pub request_id: String,
}

pub fn description(name: &str) -> Option<serde_json::Value> {
    let schema = match name {
        "publication" | "prepare_publication_change" => {
            serde_json::to_value(schemars::schema_for!(Prepare)).ok()?
        }
        "query_publication" => serde_json::to_value(schemars::schema_for!(Query)).ok()?,
        "publish_pdf" => serde_json::to_value(schemars::schema_for!(Publish)).ok()?,
        "get_publication_result" => {
            serde_json::to_value(schemars::schema_for!(ResultQuery)).ok()?
        }
        _ => return None,
    };
    Some(serde_json::json!({
        "name":name,"version":1,"native_type":false,"input_schema":schema,
        "parameters_schema":schema,"units":{"model_length":"m","paper_length":"mm"},
        "method":if name=="publication" {"prepare_publication_change"} else {name},
        "semantics":"Saved-view, engineering-viewpoint (Section/Elevation/Interior Elevation/Detail/3D Document) and live model-schedule layout sources, publisher set readback and immutable A3 PDF output. Optional auto_grid_dimensions=true adds two-tier adjacent/overall grid dimensions outside an orthogonal plan (default off, byte-identical historic output). Optional title_block adds the standard A3 bottom-right Chinese title block (project name, drawing name, scale, level/source, drawing number, date/revision; default off). prepare_publication_change lowers one typed edit into the existing shared batch/preview service; fresh target/model/context, original record SHA guards, commit_change/cancel_operation/undo_operation and document persistence apply. UpdateView preserves saved display settings unless use_current_settings=true. Viewpoint layouts keep view_id=0 and carry source={kind:'viewpoint',viewpoint_kind,id,marker_id?,crop_m?,scale}; schedule layouts keep view_id=0 and carry source={kind:'schedule',schedule_name,page_index?} (1-based page, max 40 rows per page at 1:1 paper millimetres; quantities are recomputed from the same live geometry as query_schedule, partial pages carry explicit table and receipt warnings, out-of-range pages reject, and the footer omits a meaningless 1:1 scale); deleting or renaming a schedule still referenced by a layout is rejected atomically naming that layout. Multi-source layouts use native format 59 while legacy saved-view layouts keep their original format and bytes. publish_pdf requires current target/revision and existing write authorization; rendering uses captured inputs on a worker, never edits the document. Each request_id owns a new directory, existing outputs are never overwritten. Unknown outcome: query get_publication_result with the ORIGINAL target/directory/request ID, never replay. Manual drawings retain their stored snapshot and report stale sources; automatic drawings use current inputs. Full contracts are discovered individually to preserve the aggregate transport budget."
    }))
}

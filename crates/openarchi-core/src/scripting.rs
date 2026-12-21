//! Script-generated declarations; no executable code is evaluated inside the app.
use crate::{automation::Target, automation_registry::NativeBatch, model::Project};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Explicit conflict policy for controlled re-runs of a prior script run.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    #[default]
    RejectUserModified,
    PreserveUserModified,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct UpdatePolicy {
    #[serde(default)]
    pub conflict: ConflictPolicy,
    /// Off by default: obsolete script outputs are never deleted implicitly.
    #[serde(default)]
    pub remove_obsolete: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub version: u32,
    pub run_id: String,
    pub source: String,
    pub source_sha256: String,
    pub parameters: serde_json::Value,
    pub input_sha256: String,
    pub assumptions: Vec<String>,
    /// Existing committed run whose stable keys should be re-used on a re-run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_run_id: Option<String>,
    /// Only meaningful with `base_run_id`; absent means reject user-modified output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_policy: Option<UpdatePolicy>,
}
impl Source {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.version, 1 | 2)
            || !crate::storage::valid_document_identity(&self.run_id)
            || !crate::storage::valid_document_identity(&self.input_sha256)
            || self.source.is_empty()
            || self.source.len() > 16384
            || format!("{:x}", Sha256::digest(self.source.as_bytes())) != self.source_sha256
            || !self.parameters.is_object()
            || serde_json::to_vec(&self.parameters)
                .map_err(|e| e.to_string())?
                .len()
                > 8192
            || self.assumptions.len() > 16
            || self.assumptions.iter().any(|s| s.len() > 512)
            || self
                .base_run_id
                .as_ref()
                .is_some_and(|id| !crate::storage::valid_document_identity(id))
            || (self.version == 1 && (self.base_run_id.is_some() || self.update_policy.is_some()))
        {
            return Err("Invalid bounded script source or fingerprint".into());
        }
        Ok(())
    }
    pub fn update_policy(&self) -> UpdatePolicy {
        self.update_policy.unwrap_or_default()
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub source: Source,
    pub outputs: BTreeMap<String, u64>,
    pub fingerprints: BTreeMap<String, String>,
    /// Stable keys deliberately left untouched because the user modified them
    /// (or their layer is locked) while running under `preserve_user_modified`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_user_modified: Vec<String>,
    /// Stable keys deleted because they disappeared from the script and were
    /// still unchanged and unprotected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_keys: Vec<String>,
}
impl Record {
    pub fn validate(&self) -> Result<(), String> {
        self.source.validate()?;
        // Every output key becomes a native Element.semantic_key on commit, so
        // it must satisfy the same governance alphabet enforced elsewhere.
        if self
            .outputs
            .keys()
            .any(|key| crate::governance::validate_semantic_key(key).is_err())
        {
            return Err("Invalid script output mapping".into());
        }
        let max_outputs = if self.source.version == 1 { 32 } else { 256 };
        if self.outputs.len() > max_outputs
            || self.outputs.keys().ne(self.fingerprints.keys())
            || (self.source.version == 1 && self.outputs.is_empty())
            || (self.outputs.is_empty() && self.removed_keys.is_empty())
            || self.skipped_user_modified.len() > max_outputs
            || self.removed_keys.len() > max_outputs
            || self
                .outputs
                .iter()
                .any(|(k, id)| k.is_empty() || k.len() > 64 || *id == 0)
            || self
                .fingerprints
                .values()
                .any(|v| !crate::storage::valid_document_identity(v))
            || self
                .skipped_user_modified
                .iter()
                .any(|key| key.is_empty() || key.len() > 64 || !self.outputs.contains_key(key))
            || self
                .removed_keys
                .iter()
                .any(|key| key.is_empty() || key.len() > 64 || self.outputs.contains_key(key))
        {
            return Err("Invalid script output mapping".into());
        }
        Ok(())
    }
    /// True when this record cannot be represented by the pre-v60 script format.
    pub fn needs_v2_format(&self) -> bool {
        self.source.version == 2
            || self.source.base_run_id.is_some()
            || self.source.update_policy.is_some()
            || !self.skipped_user_modified.is_empty()
            || !self.removed_keys.is_empty()
    }
    pub fn status(&self, project: &Project) -> serde_json::Value {
        serde_json::json!({"run_id":self.source.run_id,"base_run_id":self.source.base_run_id,"outputs":self.outputs.iter().map(|(key,id)| {
            let current=project.elements.iter().find(|e|e.id==*id).and_then(|e|crate::automation_journal::canonical_hash(e).ok());
            serde_json::json!({"key":key,"id":id,"skipped":self.skipped_user_modified.contains(key),"status":match current {None=>"missing",Some(hash) if self.fingerprints.get(key)==Some(&hash)=>"unchanged",_=>"user_modified"}})
        }).collect::<Vec<_>>(),"skipped_user_modified":self.skipped_user_modified,"removed_keys":self.removed_keys,"source":self.source,"rerun":"controlled re-run re-uses stable keys; user-modified outputs are never overwritten or deleted implicitly"})
    }
}
pub fn validate_records(records: &[Record]) -> Result<(), String> {
    if records.len() > 64 {
        return Err("Script provenance capacity reached".into());
    }
    let mut ids = std::collections::BTreeSet::new();
    for record in records {
        record.validate()?;
        if !ids.insert(&record.source.run_id) {
            return Err("Duplicate script run".into());
        }
    }
    Ok(())
}
#[derive(Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prepare {
    pub target: Target,
    pub expected_revision: u64,
    pub expected_context_revision: String,
    pub source: Source,
    #[schemars(with = "MassBatchSchema")]
    pub change: NativeBatch,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inspect {
    pub target: Target,
    pub run_id: String,
}

// Schema is a deliberately bounded subset of the accepted script wire shapes,
// not the entire BIM edit catalog. It never embeds large spec schemas.
#[allow(dead_code)]
#[derive(schemars::JsonSchema)]
#[schemars(deny_unknown_fields)]
struct MassBatchSchema {
    #[schemars(range(min = 1, max = 1))]
    version: u32,
    /// Up to 256 stable keys; the host validates every v2 geometry strictly.
    #[schemars(length(max = 256))]
    creates: Vec<MassCreateSchema>,
    /// Controlled re-run edits; validated by the shared native batch service.
    #[schemars(length(max = 512))]
    edits: Vec<serde_json::Value>,
}
#[allow(dead_code)]
#[derive(schemars::JsonSchema)]
#[schemars(deny_unknown_fields)]
struct MassCreateSchema {
    name: String,
    story: u32,
    layer: u32,
    /// Built-in material name, project surface name (e.g. a surface declared
    /// with `surface.define`), or decimal SurfaceId.
    material: String,
    /// Geometry object; see the Python SDK (`mass`, `wall`, `slab`, `opening`,
    /// `column`, `beam`, `roof`, `curtain_wall`, `stair`, `railing`,
    /// `void_opening`, `corner_window`, `zone`). The compact aggregate schema
    /// deliberately omits full architectural spec schemas.
    geometry: serde_json::Value,
}

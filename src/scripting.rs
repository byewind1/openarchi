//! Script-generated declarations; no executable code is evaluated inside the app.
use crate::{automation::Target, automation_registry::NativeBatch, model::Project};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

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
}
impl Source {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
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
        {
            return Err("Invalid bounded script source or fingerprint".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub source: Source,
    pub outputs: BTreeMap<String, u64>,
    pub fingerprints: BTreeMap<String, String>,
}
impl Record {
    pub fn validate(&self) -> Result<(), String> {
        self.source.validate()?;
        if self.outputs.is_empty()
            || self.outputs.len() > 32
            || self.outputs.keys().ne(self.fingerprints.keys())
            || self
                .outputs
                .iter()
                .any(|(k, id)| k.is_empty() || k.len() > 64 || *id == 0)
            || self
                .fingerprints
                .values()
                .any(|v| !crate::storage::valid_document_identity(v))
        {
            return Err("Invalid script output mapping".into());
        }
        Ok(())
    }
    pub fn status(&self, project: &Project) -> serde_json::Value {
        serde_json::json!({"run_id":self.source.run_id,"outputs":self.outputs.iter().map(|(key,id)| {
            let current=project.elements.iter().find(|e|e.id==*id).and_then(|e|crate::automation_journal::canonical_hash(e).ok());
            serde_json::json!({"key":key,"id":id,"status":match current {None=>"missing",Some(hash) if self.fingerprints.get(key)==Some(&hash)=>"unchanged",_=>"user_modified"}})
        }).collect::<Vec<_>>(),"source":self.source,"rerun":"new proposal only; no overwrite or automatic execution"})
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

// Schema is deliberately the accepted v1 subset, not the entire BIM edit catalog.
#[allow(dead_code)]
#[derive(schemars::JsonSchema)]
#[schemars(deny_unknown_fields)]
struct MassBatchSchema {
    #[schemars(range(min = 1, max = 1))]
    version: u32,
    #[schemars(length(min = 1, max = 32))]
    creates: Vec<MassCreateSchema>,
    #[schemars(default, length(max = 0))]
    edits: Vec<serde_json::Value>,
}
#[allow(dead_code)]
#[derive(schemars::JsonSchema)]
#[schemars(deny_unknown_fields)]
struct MassCreateSchema {
    name: String,
    story: u32,
    layer: u32,
    material: crate::automation_registry::NativeMaterial,
    geometry: MassGeometrySchema,
}
#[allow(dead_code)]
#[derive(schemars::JsonSchema)]
#[schemars(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum MassGeometrySchema {
    ConceptMass {
        outline: Vec<crate::automation_registry::XY>,
        #[schemars(default)]
        holes: Vec<Vec<crate::automation_registry::XY>>,
        height: f64,
        #[schemars(default)]
        bottom_offset: f64,
    },
}
